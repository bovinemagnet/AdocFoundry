//! The workspace window: title bar, sidebar, editor tabs, outline, search panel and status bar.
//!
//! Views render engine state and dispatch commands. Opening a tab follows the engine's active
//! tab, a page or an image, so link following, back/forward and palette commands all arrive the
//! same way.

use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    rc::Rc,
};

use adoc_core::{LineIndex, SourceRange};
use adoc_engine::{
    commands::ids, count_words, CommandArgs, CommandOutcome, DocBookExportArgs, DocumentId,
    DocxExportArgs, EditPreview, EditorMode, EngineEvent, EpubExportArgs, ExportArgs,
    ExportSummary, ExportTarget, KindleExportArgs, KindleFormat, NavigationPosition,
    OpenDisposition, ResourceFamily, SidebarPanel, TabItem, ThemePreference,
};
use gpui::{
    div, prelude::FluentBuilder as _, px, App, AppContext as _, Context, Entity, FocusHandle,
    Focusable, InteractiveElement as _, IntoElement, ParentElement as _, PathPromptOptions, Render,
    SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Window,
};
use gpui_component::{
    button::{Button, ButtonVariants as _},
    checkbox::Checkbox,
    command::{Command, CommandItem, CommandState},
    h_flex,
    input::{Editor, EditorState, Input, InputState},
    list::ListItem,
    menu::{ContextMenuExt as _, DropdownMenu as _, PopupMenuItem},
    notification::Notification,
    resizable::{h_resizable, resizable_panel},
    select::{Select, SelectState},
    status_bar::StatusBar,
    tab::{Tab, TabBar},
    tooltip::Tooltip,
    tree::{tree, TreeEvent, TreeState},
    v_flex, ActiveTheme as _, Disableable as _, IconName, Sizable as _, TitleBar, WindowExt as _,
};

use crate::{
    app::{open_secondary_window, AppState, WindowKind},
    attribute_view::{AttributeEvent, AttributeView},
    editor::{bindings::*, language, SourceEditorEvent, SourceEditorView},
    graph_view::{GraphMode, GraphView},
    image_view::{ActualSize, FitToWindow, FitWidth, ImageView, ZoomIn, ZoomOut},
    menus::AppMenu,
    pickers::{self, Picked},
    preview::{PreviewEvent, PreviewView},
    references_view::{ReferencesEvent, ReferencesView},
    search_view::SearchView,
    sidebar,
    visual::{VisualEvent, VisualView},
};

mod authoring_picker;
mod build_site;
mod collaboration;
mod comments;
mod delete_file;
mod file_actions;
mod font_picker;
mod impact;
mod new_project;
mod theme_picker;

/// Follows the link at `offset` in `document`: the engine opens and activates the target, and the
/// workspace view reacts to that. Images open in an image tab and attachments as text; the
/// engine hands back only a PDF inside the workspace for the system's viewer.
pub fn follow_link(
    app: Entity<AppState>,
    document: DocumentId,
    offset: usize,
    _window: &mut Window,
    cx: &mut App,
) {
    let outcome = app.update(cx, |app, cx| {
        app.invoke(
            ids::NAVIGATE_FOLLOW_LINK,
            CommandArgs::Offset {
                id: document,
                offset,
            },
            cx,
        )
    });
    // A failure is reported by the window, through `EngineEvent::CommandFailed`.
    if let Ok(CommandOutcome::External(path)) = outcome {
        crate::files_view::open_externally(&path, cx);
    }
}

/// Opens `url` in the system's browser or mail client when it is a web or mail address
/// (`adoc_engine::is_web_address`); anything else (`file:`, another program's scheme, a
/// relative address) is not opened, and a notification shows it with a button to copy it.
pub fn open_address(url: &str, window: &mut Window, cx: &mut App) {
    if adoc_engine::is_web_address(url) {
        crate::files_view::open_url(url, cx);
        return;
    }
    let copied = url.to_owned();
    window.push_notification(
        Notification::new()
            .message(format!(
                "Only web and mail addresses open from a page; {url} was not opened."
            ))
            .action(move |_, _, _| {
                let copied = copied.clone();
                Button::new("copy-address")
                    .label("Copy Address")
                    .on_click(move |_, _, cx| {
                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(copied.clone()));
                    })
            }),
        cx,
    );
}

/// How long typing must pause before the outline and problems list are rebuilt.
const SETTLE: std::time::Duration = std::time::Duration::from_millis(300);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum SidebarTab {
    Navigation,
    Families,
    Files,
    Problems,
    Quality,
    Changes,
    Graph,
    /// Shown once a site build has started.
    Build,
    /// Shown once an impact analysis has been asked for.
    Impact,
    /// Shown while a collaboration session runs.
    Session,
    /// Shown while the active page has comments, or one is being written (#762).
    Comments,
}

/// What a tab shows: a page's source editor, or an image.
#[derive(Clone)]
enum TabView {
    Editor(Entity<SourceEditorView>),
    Image(Entity<ImageView>),
}

impl TabView {
    fn item(&self, cx: &App) -> TabItem {
        match self {
            Self::Editor(editor) => TabItem::Document(editor.read(cx).document()),
            Self::Image(image) => TabItem::Image(image.read(cx).image()),
        }
    }

    fn editor(&self) -> Option<&Entity<SourceEditorView>> {
        match self {
            Self::Editor(editor) => Some(editor),
            Self::Image(_) => None,
        }
    }

    /// Whether the tab's view, or anything in it, has focus.
    fn contains_focus(&self, window: &Window, cx: &App) -> bool {
        match self {
            Self::Editor(editor) => editor.read(cx).focus_handle(cx),
            Self::Image(image) => image.read(cx).focus_handle(cx),
        }
        .contains_focused(window, cx)
    }
}

/// The arguments naming `item` to the commands that act on tabs.
pub(crate) fn item_args(item: TabItem) -> CommandArgs {
    match item {
        TabItem::Document(id) => CommandArgs::Document(id),
        TabItem::Image(id) => CommandArgs::Image(id),
    }
}

/// A tab being dragged along the strip: dropped on another tab, it takes that tab's place.
#[derive(Clone)]
struct DraggedTab {
    item: TabItem,
    label: SharedString,
}

impl Render for DraggedTab {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_2()
            .py_0p5()
            .text_sm()
            .rounded(cx.theme().radius)
            .border_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().popover)
            .text_color(cx.theme().popover_foreground)
            .child(self.label.clone())
    }
}

/// What the user chose when asked about unsaved pages on closing the window or quitting.
#[derive(Clone, Copy)]
enum CloseAnswer {
    Save,
    Discard,
    Cancel,
}

/// What asks about unsaved pages: closing the window, or quitting the app.
#[derive(Clone, Copy, PartialEq)]
enum Leaving {
    Window,
    App,
}

pub struct WorkspaceView {
    app: Entity<AppState>,
    focus_handle: FocusHandle,
    /// Closing the window was answered: it closes without asking again.
    closing: bool,
    tabs: Vec<TabView>,
    /// The visual editor of each document shown in visual or split mode.
    visuals: HashMap<DocumentId, Entity<VisualView>>,
    active_tab: usize,
    /// The tab strip's scroll, so the active tab can be kept in view.
    tab_scroll: gpui::ScrollHandle,
    /// Frames still to request the active tab's reveal on; see [`Self::reveal_active_tab`].
    tab_reveals: std::cell::Cell<u8>,
    /// The Build panel's log, kept scrolled to its end as lines arrive.
    build_scroll: gpui::UniformListScrollHandle,
    /// The playbook folders whose build the user agreed to run in this window.
    trusted_builds: HashSet<PathBuf>,
    /// A shared file a guest asked to open, shown once its text arrives.
    pending_shared_open: Option<u64>,
    /// Whether the guest's link was up when last shown, so a drop is told once.
    shown_connected: Option<bool>,
    /// The folder the missing-playbook notice was last shown for, so it shows once per folder.
    playbook_notice_shown: Option<PathBuf>,
    /// The component version the Impact panel shows, or all.
    impact_filter: Option<impact::ImpactFacet>,
    /// The tab last right-clicked, which the tab strip's menu acts on; `None` over empty strip.
    tab_menu_target: Rc<Cell<Option<TabItem>>>,
    sidebar_tab: SidebarTab,
    /// The Comments panel's box being written in, and whether resolved comments show.
    comments: comments::CommentsPanel,
    navigation: Entity<TreeState>,
    families: Entity<TreeState>,
    /// The rows of Navigation and Modules as last built, kept to show again when a bulk
    /// operation opens or closes branches.
    nav_nodes: Vec<sidebar::Node>,
    family_nodes: Vec<sidebar::Node>,
    /// The theme warnings shown already, so each is said once.
    theme_warnings: std::collections::HashSet<String>,
    /// The file the sidebar trees last followed, with `[sidebar] follow_active`: they follow
    /// again only once another becomes active, so a branch closed over it stays closed.
    followed: Option<PathBuf>,
    /// The file Navigation and Modules each still have to reveal once a rebuilt tree has a row
    /// for it, as while the workspace is first indexed.
    nav_follow: Option<PathBuf>,
    families_follow: Option<PathBuf>,
    /// The Files panel: the folders and files on disk.
    files: Entity<crate::files_view::FilesView>,
    /// The panel menu opened from the keyboard, and what closes it.
    sidebar_menu: Option<(
        SidebarPanel,
        Entity<gpui_component::menu::PopupMenu>,
        Subscription,
    )>,
    problems: Entity<TreeState>,
    /// How many problems the workspace has, and how many the Problems filter lets through.
    problem_count: usize,
    problems_shown: usize,
    /// Which problems the Problems panel lists, set from its filter bar or the Quality overview.
    problem_filter: adoc_engine::ProblemFilter,
    /// What the filter bar offers, from the problems there are.
    problem_facets: sidebar::ProblemFacets,
    /// The Quality overview, from the engine's kept audit, and whether the audit has changed
    /// since: it is built again only when shown.
    quality: crate::quality_view::Overview,
    quality_outdated: bool,
    /// The pages whose tabs show unsaved edits, as last drawn.
    shown_dirty: std::collections::HashSet<DocumentId>,
    /// The Changes panel's rows, built when Git status or the open pages change.
    change_rows: Option<Vec<(Option<String>, Vec<sidebar::ChangeRow>)>>,
    /// The words of the selection the status bar last counted, by page, version and range.
    selection_words: std::cell::Cell<Option<(SelectionKey, usize)>>,
    outline: Entity<TreeState>,
    outline_stale: bool,
    /// True from an edit until typing pauses; the outline and problems wait for the pause.
    unsettled: bool,
    _settle: Option<gpui::Task<()>>,
    search: Entity<SearchView>,
    show_search: bool,
    /// Find References' results, shown in the search panel's place.
    references: Entity<ReferencesView>,
    show_references: bool,
    /// Inspect Attribute's result, shown in the search panel's place.
    attribute: Entity<AttributeView>,
    show_attribute: bool,
    palette: Entity<CommandState>,
    /// The ☰ application menu in the title bar.
    app_menu: Entity<AppMenu>,
    preview: Entity<PreviewView>,
    /// The preview's own window while it is detached.
    detached: Option<(
        gpui::WindowHandle<gpui_component::Root>,
        Entity<PreviewView>,
    )>,
    revealed: Option<NavigationPosition>,
    /// The Graph panel: the active page's local graph.
    graph: Entity<GraphView>,
    /// The graph window, while it is open.
    graph_window: Option<(gpui::WindowHandle<gpui_component::Root>, Entity<GraphView>)>,
    settings_window: Option<gpui::WindowHandle<gpui_component::Root>>,
    /// What was last found wrong with the settings, and said.
    settings_warnings: Vec<String>,
    /// A signed commit is being made, to be pushed once it is (Commit and Push).
    push_after_commit: bool,
    _subscriptions: Vec<Subscription>,
    /// The subscription to each editor, visual editor and detached preview, kept while the
    /// window holds the view ([`WorkspaceView::forget_released_views`]).
    view_subscriptions: HashMap<gpui::EntityId, Subscription>,
}

/// The panel whose branches the tree `id` of [`WorkspaceView::render_tree`] opens and closes.
fn expansion_panel(id: &str) -> Option<SidebarPanel> {
    match id {
        "nav" => Some(SidebarPanel::Navigation),
        "families" => Some(SidebarPanel::Modules),
        _ => None,
    }
}

/// The menu of a Navigation or Modules panel: commands that act on the whole panel, whichever
/// row was right-clicked, and never open a page.
fn expansion_menu(
    menu: gpui_component::menu::PopupMenu,
    panel: SidebarPanel,
    app: &Entity<AppState>,
    cx: &App,
) -> gpui_component::menu::PopupMenu {
    let name = match panel {
        SidebarPanel::Navigation => "Navigation",
        SidebarPanel::Modules => "Modules",
    };
    let can_collapse = app.read(cx).engine.can_collapse_one_level(panel);
    let item = |label: &'static str, command: adoc_engine::CommandId| {
        let app = app.clone();
        PopupMenuItem::new(label).on_click(move |_, _, cx| {
            app.update(cx, |app, cx| {
                let _ = app.invoke(command, CommandArgs::Panel(panel), cx);
            });
        })
    };
    menu.label(format!("All of {name}"))
        .item(item("Expand All", ids::SIDEBAR_EXPAND_ALL))
        .item(item("Collapse All", ids::SIDEBAR_COLLAPSE_ALL))
        .item(item("Collapse One Level", ids::SIDEBAR_COLLAPSE_ONE_LEVEL).disabled(!can_collapse))
        .separator()
        .item(item(
            "Reset to Configured Default",
            ids::SIDEBAR_RESET_EXPANSION,
        ))
}

/// What hovering a preview tab says.
pub(crate) const PREVIEW_TAB_TOOLTIP: &str = "Preview tab — edit or double-click to keep open.";

/// A sidebar row's label: one line, cut off with an ellipsis where the panel is too narrow,
/// with the whole text in a tooltip. The tree's rows have one fixed height, so they cannot wrap.
fn tree_label(tree: &'static str, index: usize, label: SharedString) -> impl IntoElement {
    let full = label.clone();
    div()
        .id(("tree-label", index))
        .debug_selector(move || format!("{tree}-row-{index}"))
        .flex_1()
        .min_w_0()
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis()
        .child(label)
        .tooltip(move |window, cx| {
            #[cfg(test)]
            LAST_TREE_TOOLTIP.with(|last| *last.borrow_mut() = Some(full.clone()));
            Tooltip::new(full.clone()).build(window, cx)
        })
}

#[cfg(test)]
thread_local! {
    /// The text of the last sidebar tooltip built, for tests.
    pub(crate) static LAST_TREE_TOOLTIP: std::cell::RefCell<Option<SharedString>> =
        const { std::cell::RefCell::new(None) };
}

/// A symbol as the Go to Symbol list shows it: an anchor as `#id`, then where it is.
fn symbol_label(symbol: &adoc_engine::SymbolMatch) -> String {
    let name = match symbol.kind {
        adoc_engine::WorkspaceSymbolKind::Anchor => format!("#{}", symbol.name),
        _ => symbol.name.clone(),
    };
    format!("{name}  —  {}", symbol.detail)
}

/// The engine's commands the palette offers: those that apply now, so the visual editor's are
/// listed only while the active document is shown visually.
pub(crate) fn palette_commands(engine: &adoc_engine::Engine) -> Vec<&adoc_engine::CommandSpec> {
    engine
        .commands()
        .all()
        .filter(|spec| engine.command_available(spec.id))
        .collect()
}

/// A palette row that shows its command's `keys` after its title.
fn with_keys(item: CommandItem, spec: &adoc_engine::CommandSpec, keys: String) -> CommandItem {
    let (title, id) = (spec.title, spec.id);
    item.child(move |_, cx| {
        let strokes = shown_keys(&keys, cx);
        h_flex()
            .w_full()
            .justify_between()
            .gap_4()
            .child(title)
            .child(
                h_flex()
                    .gap_1()
                    .debug_selector(|| format!("palette-keys-{}-{keys}", id.as_str()))
                    .children(strokes.into_iter().map(gpui_component::kbd::Kbd::new)),
            )
    })
}

/// An Open Recent row: the folder's name above its path, both searched.
fn recent_folder_row(folder: &Path, muted: gpui::Hsla) -> CommandItem {
    let name: SharedString = folder
        .file_name()
        .map_or_else(
            || folder.display().to_string(),
            |name| name.to_string_lossy().into_owned(),
        )
        .into();
    let path: SharedString = folder.display().to_string().into();
    CommandItem::new()
        .label(name.clone())
        .keywords([path.clone()])
        .child(move |_, _| {
            v_flex()
                .overflow_hidden()
                .child(div().truncate().child(name.clone()))
                .child(
                    div()
                        .truncate()
                        .text_xs()
                        .text_color(muted)
                        .child(path.clone()),
                )
        })
}

/// A Quick Open row: the title (else the file name) above the resource id and the path.
fn quick_open_row(item: &adoc_engine::QuickOpenItem, muted: gpui::Hsla) -> CommandItem {
    let name = item
        .relative_path
        .rsplit('/')
        .next()
        .unwrap_or(&item.relative_path)
        .to_owned();
    let heading: SharedString = item.title.clone().unwrap_or(name).into();
    let resource_id = item.resource_id.clone();
    let path: SharedString = item.relative_path.clone().into();
    CommandItem::new()
        .label(heading.clone())
        .child(move |_, _| {
            v_flex()
                .overflow_hidden()
                .child(div().truncate().child(heading.clone()))
                .child(
                    h_flex()
                        .gap_3()
                        .text_xs()
                        .text_color(muted)
                        .when_some(resource_id.clone(), |row, id| {
                            row.child(div().flex_none().child(id))
                        })
                        .child(div().truncate().child(path.clone())),
                )
        })
}

/// What the notification says about a finished export: the file and its pages with the first
/// warning, or the error, which names the file and line it comes from.
/// An export of `target` in `theme`, its output still to be chosen.
fn export_args(target: ExportTarget, theme: Option<String>) -> ExportArgs {
    ExportArgs {
        target,
        output: PathBuf::new(),
        theme,
        standards: Vec::new(),
        fonts_dir: None,
        typst: None,
        attributes: Vec::new(),
    }
}

/// A Word export of `target` to `output`, with the settings' paper and orientation.
fn docx_export(target: ExportTarget, output: PathBuf) -> CommandArgs {
    docx_export_in(target, output, None)
}

/// A Word export of `target` to `output` in `look`, or the default look.
fn docx_export_in(
    target: ExportTarget,
    output: PathBuf,
    look: Option<adoc_engine::LookChoice>,
) -> CommandArgs {
    CommandArgs::ExportDocx(DocxExportArgs {
        target,
        output,
        attributes: Vec::new(),
        paper: None,
        landscape: None,
        look,
    })
}

/// A Kindle export of `target` to `output` in `format`.
fn kindle_export(target: ExportTarget, format: KindleFormat, output: PathBuf) -> CommandArgs {
    CommandArgs::ExportKindle(KindleExportArgs::new(target, format, output))
}

/// An EPUB export of `target` to `output`.
fn epub_export(target: ExportTarget, output: PathBuf) -> CommandArgs {
    CommandArgs::ExportEpub(EpubExportArgs::new(target, output))
}

/// A DocBook export of `target` to `output`, its pictures beside it as the settings say.
fn docbook_export(target: ExportTarget, output: PathBuf) -> CommandArgs {
    CommandArgs::ExportDocBook(DocBookExportArgs::new(target, output))
}

/// The Kindle formats as the format picker offers them, `default` first.
fn kindle_formats(default: KindleFormat) -> Vec<(KindleFormat, String)> {
    let label = |format: KindleFormat| match format {
        KindleFormat::Azw3 => "AZW3 (KF8): read by most Kindles and Kindle apps".to_owned(),
        KindleFormat::Kfx => "KFX (KF10): current Kindles' own format".to_owned(),
    };
    let mut formats = vec![default];
    formats.extend(
        [KindleFormat::Azw3, KindleFormat::Kfx]
            .into_iter()
            .filter(|format| *format != default),
    );
    formats
        .into_iter()
        .map(|format| (format, label(format)))
        .collect()
}

/// How a picker shows a look: its name, and what kind of look it is and where.
fn look_label(look: &adoc_engine::DocxLookItem) -> String {
    match (look.kind, &look.path) {
        (adoc_engine::LookKind::PdfTheme, Some(path)) => {
            format!("{} — PDF theme, {}", look.name, path.display())
        }
        (adoc_engine::LookKind::PdfTheme, None) => format!("{} (bundled PDF theme)", look.name),
        (adoc_engine::LookKind::Template, Some(path)) => {
            format!("{} — Word template, {}", look.name, path.display())
        }
        _ => look.name.clone(),
    }
}

/// How a finished export names the look it used.
fn look_phrase(look: &adoc_engine::ExportLook) -> String {
    let name = look.path.as_deref().and_then(Path::file_name).map_or_else(
        || look.name.clone(),
        |name| name.to_string_lossy().into_owned(),
    );
    match look.kind {
        adoc_engine::LookKind::PdfTheme => format!("with the PDF theme {name}"),
        adoc_engine::LookKind::Template => format!("with the Word template {name}"),
        adoc_engine::LookKind::None => "with no theme".to_owned(),
    }
}

/// A PDF or HTML export of `target` in `theme` to `output`.
fn pdf_export(target: ExportTarget, theme: Option<String>, output: PathBuf) -> CommandArgs {
    CommandArgs::Export(ExportArgs {
        output,
        ..export_args(target, theme)
    })
}

/// Whether a finished export's notification offers to open `output` in the system's
/// application for it: never an EPUB book, since no reading application is launched for one,
/// nor a DocBook document, which is for a DocBook toolchain, not a viewer.
pub(crate) fn opens_after_export(output: &Path) -> bool {
    !output.extension().is_some_and(|extension| {
        extension.eq_ignore_ascii_case("epub") || extension.eq_ignore_ascii_case("xml")
    })
}

pub(crate) fn export_message(output: &Path, result: &Result<ExportSummary, String>) -> String {
    let is = |wanted: &str| {
        output
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case(wanted))
    };
    let (html, docx) = (is("html"), is("docx"));
    let kindle = is("azw3") || is("kfx");
    let epub = is("epub");
    let docbook = is("xml");
    match result {
        Ok(summary) => {
            // Information notes, such as the pages left out of a book, are not warnings.
            let warnings: Vec<&adoc_engine::ExportDiagnostic> = summary
                .diagnostics
                .iter()
                .filter(|diagnostic| {
                    diagnostic.severity != adoc_core::DiagnosticSeverity::Information
                })
                .collect();
            let name = output
                .file_name()
                .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
            let mut message = if html {
                format!("Exported {name}")
            } else if kindle || epub || docbook {
                // A Kindle, an EPUB reader or a DocBook processor lays out its own pages; these
                // are the AsciiDoc pages the output holds.
                let plural = if summary.pages == 1 { "" } else { "s" };
                format!("Exported {name} ({} AsciiDoc page{plural})", summary.pages)
            } else if docx {
                // Word lays out its own pages; these are the AsciiDoc pages it holds.
                let plural = if summary.pages == 1 { "" } else { "s" };
                let look = summary
                    .look
                    .as_ref()
                    .map_or_else(String::new, |look| format!(" {}", look_phrase(look)));
                format!(
                    "Exported {name} ({} AsciiDoc page{plural}){look}{}",
                    summary.pages,
                    if summary.protected { ", read-only" } else { "" }
                )
            } else {
                format!("Exported {name} ({} pages)", summary.pages)
            };
            let left_out = summary.excluded.len();
            if left_out > 0 {
                message.push_str(&format!(
                    "; {left_out} page{} left out (:exclude-export:)",
                    if left_out == 1 { "" } else { "s" }
                ));
            }
            if let Some(first) = warnings.first() {
                message.push_str(&format!(
                    "; {} warning{}: {first}",
                    warnings.len(),
                    if warnings.len() == 1 { "" } else { "s" },
                ));
            }
            message
        }
        Err(error) if html => format!("HTML export failed: {error}"),
        Err(error) if docx => format!("Word export failed: {error}"),
        Err(error) if kindle => format!("Kindle export failed: {error}"),
        Err(error) if epub => format!("EPUB export failed: {error}"),
        Err(error) if docbook => format!("DocBook export failed: {error}"),
        Err(error) => format!("PDF export failed: {error}"),
    }
}

impl WorkspaceView {
    pub fn new(
        app: Entity<AppState>,
        folder: Option<std::path::PathBuf>,
        files: Vec<std::path::PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let preview = cx.new(|cx| PreviewView::new(app.clone(), false, window, cx));
        let navigation = cx.new(|cx| TreeState::new(cx));
        let families = cx.new(|cx| TreeState::new(cx));
        let mut subscriptions = vec![
            cx.subscribe_in(&app, window, Self::on_engine_event),
            cx.subscribe(&preview, Self::on_preview_event),
            Self::record_expansion(&navigation, SidebarPanel::Navigation, cx),
            Self::record_expansion(&families, SidebarPanel::Modules, cx),
            // `[editor] auto_save = "on_focus_change"` saves when the window loses focus.
            cx.observe_window_activation(window, |this, window, cx| {
                if !window.is_window_active() {
                    this.app.update(cx, |app, _| app.engine.focus_lost());
                }
            }),
            // The session is kept for the next launch, whether the app quits or the window
            // closes first. A window that asked about unsaved pages wrote it before closing
            // them, so it is not written again with them gone.
            cx.on_app_quit(|this, cx| {
                if !this.closing {
                    this.write_session(cx);
                }
                async {}
            }),
        ];
        let closing = cx.weak_entity();
        window.on_window_should_close(cx, move |window, cx| {
            closing
                .update(cx, |this, cx| this.window_should_close(window, cx))
                .unwrap_or(true)
        });
        let workspace = cx.weak_entity();
        let search = cx.new(|cx| SearchView::new(app.clone(), workspace.clone(), window, cx));
        let references = cx.new(|_| ReferencesView::new(app.clone(), workspace.clone()));
        let attribute = cx.new(|_| AttributeView::new(app.clone(), workspace));
        // Following the system, the theme changes when the system's appearance does.
        subscriptions.push(cx.observe_window_appearance(window, |this, window, cx| {
            if this.app.read(cx).engine.settings().appearance.mode == ThemePreference::Auto {
                this.apply_theme(window, cx);
            }
        }));
        subscriptions.push(cx.subscribe(&references, |this, _, event, cx| match event {
            ReferencesEvent::Close => {
                this.show_references = false;
                cx.notify();
            }
        }));
        subscriptions.push(cx.subscribe(&attribute, |this, _, event, cx| match event {
            AttributeEvent::Close => {
                this.show_attribute = false;
                cx.notify();
            }
        }));
        let focus_handle = cx.focus_handle();
        let app_menu = cx.new(|_| AppMenu::new(app.clone(), focus_handle.clone()));
        let graph = {
            let workspace = cx.weak_entity();
            cx.new(|cx| GraphView::new(app.clone(), workspace, GraphMode::Panel, window, cx))
        };
        let mut view = Self {
            closing: false,
            focus_handle,
            tabs: Vec::new(),
            visuals: HashMap::new(),
            active_tab: 0,
            tab_scroll: gpui::ScrollHandle::new(),
            tab_reveals: std::cell::Cell::new(0),
            build_scroll: gpui::UniformListScrollHandle::new(),
            trusted_builds: HashSet::new(),
            pending_shared_open: None,
            shown_connected: None,
            playbook_notice_shown: None,
            impact_filter: None,
            tab_menu_target: Rc::default(),
            sidebar_tab: SidebarTab::Navigation,
            comments: comments::CommentsPanel::default(),
            navigation,
            families,
            nav_nodes: Vec::new(),
            family_nodes: Vec::new(),
            theme_warnings: std::collections::HashSet::new(),
            followed: None,
            nav_follow: None,
            families_follow: None,
            sidebar_menu: None,
            files: {
                let app = app.clone();
                let workspace = cx.weak_entity();
                cx.new(|cx| crate::files_view::FilesView::new(app, workspace, cx))
            },
            problems: cx.new(|cx| TreeState::new(cx)),
            problem_count: 0,
            problems_shown: 0,
            problem_filter: adoc_engine::ProblemFilter::default(),
            problem_facets: sidebar::ProblemFacets::default(),
            quality: crate::quality_view::Overview::of(&app.read(cx).engine),
            quality_outdated: false,
            shown_dirty: std::collections::HashSet::new(),
            change_rows: None,
            selection_words: std::cell::Cell::new(None),
            outline: cx.new(|cx| TreeState::new(cx)),
            outline_stale: true,
            unsettled: false,
            _settle: None,
            search,
            show_search: false,
            references,
            show_references: false,
            attribute,
            show_attribute: false,
            palette: cx.new(|cx| CommandState::new(window, cx)),
            app_menu,
            preview,
            detached: None,
            revealed: None,
            graph,
            graph_window: None,
            settings_window: None,
            settings_warnings: Vec::new(),
            push_after_commit: false,
            app,
            _subscriptions: subscriptions,
            view_subscriptions: HashMap::new(),
        };
        view.apply_theme(window, cx);
        view.warn_about_settings(window, cx);
        // Launched with nothing to open, the last session comes back.
        let restore = folder.is_none() && files.is_empty();
        if let Some(folder) = folder {
            view.open_folder(folder, window, cx);
        }
        for file in files {
            view.open_at(
                &file,
                SourceRange::default(),
                OpenDisposition::Persistent,
                window,
                cx,
            );
        }
        // The session comes back once the window is on screen with its sidebar and an empty
        // tab strip, and only if nothing was opened by then.
        if restore {
            after_first_frame(window, cx, move |this: &mut Self, window, cx| {
                let engine = &this.app.read(cx).engine;
                if engine.roots().is_empty() && engine.tab_order().is_empty() {
                    this.restore_session(window, cx);
                }
            });
        }
        // The problems found before this window opened, and the audit kept before.
        view.show_problems(cx);
        view.show_quality(cx);
        if let (Some(duration), Some(editor)) = (
            crate::typing_bench::requested(),
            view.active_editor().cloned(),
        ) {
            crate::typing_bench::start(editor, duration, window, cx);
        }
        // With no page open nothing else takes focus, and the workspace's keys need it.
        if window.focused(cx).is_none() {
            window.focus(&view.focus_handle, cx);
        }
        crate::updates::check_at_start_up(&view.app, window, cx);
        view.offer_recovery_at_start_up(window, cx);
        view
    }

    /// Offers what a session that ended left unsaved, once the window is drawn.
    fn offer_recovery_at_start_up(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let items = self.app.read(cx).engine.recoverable();
        if items.is_empty() {
            return;
        }
        let (app, workspace) = (self.app.clone(), cx.weak_entity());
        window.defer(cx, move |window, cx| {
            crate::history_view::show_recovery(app, workspace, items, window, cx);
        });
    }

    /// Brings back the session written last: the engine reopens the workspace and the tabs,
    /// and each page gets its tab, its visual editor and its caret.
    fn restore_session(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let carets = self.app.update(cx, |app, cx| {
            let carets = app.engine.restore_session();
            app.drain(cx);
            carets
        });
        let order = self.app.read(cx).engine.tab_order().to_vec();
        for item in order {
            if !self.tabs.iter().any(|tab| tab.item(cx) == item) {
                let tab = self.new_tab(item, window, cx);
                self.tabs.push(tab);
            }
            if let TabItem::Document(id) = item {
                self.sync_visual(id, window, cx);
            }
        }
        for tab in self.tabs.clone() {
            let Some(editor) = tab.editor() else {
                continue;
            };
            let id = editor.read(cx).document();
            let Some(&caret) = carets.get(&id) else {
                continue;
            };
            editor.update(cx, |editor, cx| {
                editor.reveal(SourceRange::new(caret, caret), window, cx);
            });
            if let Some(visual) = self.visuals.get(&id).cloned() {
                visual.update(cx, |visual, cx| visual.go_to(caret, cx));
            }
        }
        self.follow_active(window, cx);
    }

    /// Writes the session for the next launch, with each page's caret: the visual editor's in
    /// visual mode, else the source editor's.
    pub(crate) fn write_session(&self, cx: &App) {
        let engine = &self.app.read(cx).engine;
        let mut carets = HashMap::new();
        for editor in self.tabs.iter().filter_map(TabView::editor) {
            let id = editor.read(cx).document();
            let caret = match self.visuals.get(&id) {
                Some(visual) if engine.editor_mode(id) == EditorMode::Visual => {
                    visual.read(cx).selection().head
                }
                _ => editor.read(cx).cursor(cx),
            };
            carets.insert(id, caret);
        }
        if let Err(error) = engine.write_session(&carets) {
            eprintln!("adocfoundry: could not save the session: {error}");
        }
    }

    // --- engine events -----------------------------------------------------------------------

    fn on_engine_event(
        &mut self,
        _: &Entity<AppState>,
        event: &EngineEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let _timed = crate::typing_bench::timed("events.workspace");
        self.follow_edits(event);
        // The Changes panel's rows follow Git and the open pages' hunks.
        if matches!(
            event,
            EngineEvent::GitStatusChanged { .. }
                | EngineEvent::GitHeadChanged { .. }
                | EngineEvent::GitHunksChanged(_)
                | EngineEvent::DocumentOpened(_)
                | EngineEvent::DocumentClosed(_)
                | EngineEvent::DocumentMoved { .. }
                | EngineEvent::WorkspaceIndexed { .. }
        ) {
            self.change_rows = None;
        }
        match event {
            EngineEvent::WorkspaceIndexed { .. } => {
                self.rebuild_catalog_trees(cx);
                self.show_playbook_notice(window, cx);
            }
            EngineEvent::CatalogChanged { .. } => self.rebuild_catalog_trees(cx),
            EngineEvent::NavFilesChanged => self.rebuild_tree(SidebarPanel::Navigation, cx),
            EngineEvent::ProblemsChanged => self.show_problems(cx),
            EngineEvent::AuditChanged => self.show_quality(cx),
            EngineEvent::NavigationChanged => self.follow_active(window, cx),
            EngineEvent::ExpansionChanged(panel) => self.show_tree(*panel, cx),
            EngineEvent::PreviewTabReplaced { old, new } => {
                self.replace_tab(*old, *new, window, cx);
            }
            // The active tab may have moved out of view.
            EngineEvent::TabsReordered => self.reveal_active_tab(cx),
            // A host's shared page kept in the background loses its tab as a closed page does.
            EngineEvent::DocumentClosed(id) | EngineEvent::TabHidden(id) => {
                self.drop_tab(TabItem::Document(*id), window, cx);
            }
            EngineEvent::ImageClosed(id) => self.drop_tab(TabItem::Image(*id), window, cx),
            EngineEvent::EditorModeChanged(id) => self.sync_visual(*id, window, cx),
            EngineEvent::DocumentChanged { id, .. } if Some(*id) == self.active_document(cx) => {
                self.outline_stale = true;
                self.settle_later(cx);
            }
            EngineEvent::DocumentSaved(id) => self.reload_settings_if_edited(*id, cx),
            EngineEvent::DocumentChangedOnDisk(id) => {
                let name = self.document_name(*id, cx);
                window.push_notification(
                    format!("{name} changed on disk; your unsaved edits were kept."),
                    cx,
                );
            }
            // The status bar names the profile chosen.
            EngineEvent::AuthoringProfileChanged => cx.notify(),
            EngineEvent::SettingsChanged => {
                self.apply_theme(window, cx);
                self.warn_about_settings(window, cx);
                // `[quality] enabled` may have turned the audit on.
                self.show_quality(cx);
            }
            EngineEvent::CommentRefused { reason, .. } => {
                window.push_notification(format!("The host refused the comment: {reason}"), cx);
            }
            EngineEvent::CommandFailed { command, error } => {
                if *command == ids::GIT_COMMIT {
                    self.push_after_commit = false;
                }
                window.push_notification(format!("{command}: {error}"), cx);
            }
            EngineEvent::PreviewLayoutChanged => {
                self.place_preview(cx);
                // Docking or detaching the preview changes the strip's width.
                self.reveal_active_tab(cx);
            }
            EngineEvent::GitPushed { message } => window.push_notification(message.clone(), cx),
            EngineEvent::GitCommitted { commit, saved } => {
                let push = std::mem::take(&mut self.push_after_commit);
                self.committed(commit, saved, push, window, cx);
            }
            EngineEvent::ExportFinished { output, result } => {
                Self::export_finished(output, result, window, cx);
            }
            EngineEvent::PagesExported {
                folder,
                written,
                failed,
            } => Self::pages_exported(folder, written, failed, window, cx),
            EngineEvent::SiteBuildOutput => self.site_build_output(cx),
            EngineEvent::SessionChanged | EngineEvent::DocumentOpened(_) => {
                self.session_changed(window, cx);
            }
            EngineEvent::SiteBuildFinished { result } => {
                Self::site_build_finished(result, window, cx);
            }
            _ => {}
        }
        if self.shows(event, cx) {
            cx.notify();
        }
    }

    /// Whether `event` changes what this window draws itself: its tabs, sidebar, status bar
    /// and title. The editors, the preview, the Files panel, search results and images redraw
    /// themselves for theirs.
    fn shows(&mut self, event: &EngineEvent, cx: &App) -> bool {
        match event {
            EngineEvent::DirectoryListed(_)
            | EngineEvent::SearchResults { .. }
            | EngineEvent::PreviewReady { .. }
            | EngineEvent::PdfPreviewReady { .. }
            | EngineEvent::ModelChanged { .. }
            | EngineEvent::SpellingChanged(_)
            | EngineEvent::GitBlameChanged(_)
            | EngineEvent::ImageChanged(_)
            | EngineEvent::DiagnosticsUpdated { .. } => false,
            // The log redraws only while the Build panel shows it.
            EngineEvent::SiteBuildOutput => self.sidebar_tab == SidebarTab::Build,
            // A tab marks a page with unsaved edits: an edit redraws it only when that flips.
            EngineEvent::DocumentChanged { id, .. } => {
                let dirty = self
                    .app
                    .read(cx)
                    .engine
                    .document(*id)
                    .is_some_and(|document| document.dirty);
                if dirty {
                    self.shown_dirty.insert(*id)
                } else {
                    self.shown_dirty.remove(id)
                }
            }
            EngineEvent::DocumentSaved(id) => {
                self.shown_dirty.remove(id);
                true
            }
            _ => true,
        }
    }

    /// Creates or drops the visual editor of `id` to match its editor mode, and focuses the
    /// editor the active document now shows.
    fn sync_visual(&mut self, id: DocumentId, window: &mut Window, cx: &mut Context<Self>) {
        let mode = self.app.read(cx).engine.editor_mode(id);
        if mode == EditorMode::Source {
            self.visuals.remove(&id);
            self.forget_released_views();
        } else if !self.visuals.contains_key(&id) {
            let app = self.app.clone();
            let visual = cx.new(|cx| VisualView::new(app, id, window, cx));
            self.view_subscriptions.insert(
                visual.entity_id(),
                cx.subscribe(&visual, Self::on_visual_event),
            );
            self.visuals.insert(id, visual);
        }
        if self.active_document(cx) == Some(id) {
            self.focus_active_editor(window, cx);
        }
    }

    /// Drops the subscription to each editor, visual editor and detached preview the window no
    /// longer holds.
    fn forget_released_views(&mut self) {
        let held: std::collections::HashSet<gpui::EntityId> = self
            .tabs
            .iter()
            .filter_map(|tab| tab.editor().map(Entity::entity_id))
            .chain(self.visuals.values().map(Entity::entity_id))
            .chain(self.detached.iter().map(|(_, view)| view.entity_id()))
            .collect();
        self.view_subscriptions
            .retain(|view, _| held.contains(view));
    }

    /// Focuses the visual editor in visual mode, else the source editor, or the image viewer.
    fn focus_active_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(TabView::Image(image)) = self.tabs.get(self.active_tab) {
            let focus = image.read(cx).focus_handle(cx);
            window.focus(&focus, cx);
            return;
        }
        let Some(editor) = self.active_editor().cloned() else {
            return;
        };
        let id = editor.read(cx).document();
        let mode = self.app.read(cx).engine.editor_mode(id);
        let focus = match (mode, self.visuals.get(&id)) {
            (EditorMode::Visual, Some(visual)) => visual.read(cx).focus_handle(cx),
            _ => editor.read(cx).focus_handle(cx),
        };
        window.focus(&focus, cx);
    }

    /// Keeps the preview level with the caret of the active visual editor.
    fn on_visual_event(
        &mut self,
        visual: Entity<VisualView>,
        event: &VisualEvent,
        cx: &mut Context<Self>,
    ) {
        let VisualEvent::CaretMoved(offset) = *event;
        let id = visual.read(cx).document();
        if self.active_document(cx) != Some(id) {
            return;
        }
        self.app
            .update(cx, |app, _| app.engine.caret_moved(id, offset));
        // Side by side, the source follows the visual editor's caret.
        if self.app.read(cx).engine.editor_mode(id) == EditorMode::Split {
            if let Some(editor) = self.active_editor().cloned() {
                editor.update(cx, |editor, cx| editor.scroll_to_offset(offset, cx));
            }
        }
        let path = {
            let engine = &self.app.read(cx).engine;
            if !engine.preview_layout().scroll_sync {
                return;
            }
            let Some(document) = engine.document(id) else {
                return;
            };
            document.path.clone()
        };
        let previews = std::iter::once(self.preview.clone())
            .chain(self.detached.as_ref().map(|(_, view)| view.clone()));
        for preview in previews {
            preview.update(cx, |preview, cx| preview.reveal_source(&path, offset, cx));
        }
    }

    /// Every subscription the window holds, and the pages it remembers showing as unsaved.
    #[cfg(test)]
    pub fn kept_for_test(&self) -> (usize, usize) {
        (
            self._subscriptions.len() + self.view_subscriptions.len(),
            self.shown_dirty.len(),
        )
    }

    #[cfg(test)]
    pub fn visual_for_test(&self, id: DocumentId) -> Option<&Entity<VisualView>> {
        self.visuals.get(&id)
    }

    /// Opens the preview's own window when it is detached, and closes it when it docks or hides.
    fn place_preview(&mut self, cx: &mut Context<Self>) {
        let layout = self.app.read(cx).engine.preview_layout();
        let wants_window = layout.visible && layout.detached;
        match (&self.detached, wants_window) {
            (None, true) => {
                self.detached = open_secondary_window(self.app.clone(), WindowKind::Preview, cx)
                    .and_then(|(handle, view)| {
                        view.downcast::<PreviewView>()
                            .ok()
                            .map(|view| (handle, view))
                    });
                if let Some((_, view)) = &self.detached {
                    self.view_subscriptions
                        .insert(view.entity_id(), cx.subscribe(view, Self::on_preview_event));
                }
            }
            (Some(_), false) => {
                if let Some((handle, _)) = self.detached.take() {
                    // Fails harmlessly when the window is already closing itself.
                    let _ = handle.update(cx, |_, window, _| window.remove_window());
                }
                self.forget_released_views();
            }
            _ => {}
        }
    }

    /// Keeps the preview level with the caret of the active editor.
    fn on_editor_event(
        &mut self,
        editor: Entity<SourceEditorView>,
        event: &SourceEditorEvent,
        cx: &mut Context<Self>,
    ) {
        let SourceEditorEvent::CaretMoved(offset) = *event;
        if self.active_editor() != Some(&editor) {
            return;
        }
        let id = editor.read(cx).document();
        // Where Back returns to once another page is shown.
        self.app
            .update(cx, |app, _| app.engine.caret_moved(id, offset));
        // Side by side, the visual editor follows the source caret.
        if self.app.read(cx).engine.editor_mode(id) == EditorMode::Split {
            if let Some(visual) = self.visuals.get(&id).cloned() {
                visual.update(cx, |visual, cx| visual.reveal_offset(offset, cx));
            }
        }
        let path = {
            let engine = &self.app.read(cx).engine;
            if !engine.preview_layout().scroll_sync {
                return;
            }
            let Some(document) = engine.document(editor.read(cx).document()) else {
                return;
            };
            document.path.clone()
        };
        let previews = std::iter::once(self.preview.clone())
            .chain(self.detached.as_ref().map(|(_, view)| view.clone()));
        for preview in previews {
            preview.update(cx, |preview, cx| preview.reveal_source(&path, offset, cx));
        }
    }

    /// Scrolls the active editor to the block the user scrolled the preview to.
    fn on_preview_event(
        &mut self,
        _: Entity<PreviewView>,
        event: &PreviewEvent,
        cx: &mut Context<Self>,
    ) {
        let PreviewEvent::ScrolledTo(span) = event;
        let Some(editor) = self.active_editor().cloned() else {
            return;
        };
        let same_file = {
            let engine = &self.app.read(cx).engine;
            engine.preview_layout().scroll_sync
                && engine
                    .document(editor.read(cx).document())
                    .is_some_and(|document| document.path == span.path)
        };
        if same_file {
            editor.update(cx, |editor, cx| {
                editor.scroll_to_offset(span.range.start, cx)
            });
        }
    }

    #[cfg(test)]
    pub fn search_view_for_test(&self) -> &Entity<SearchView> {
        &self.search
    }

    #[cfg(test)]
    pub fn active_editor_for_test(&self) -> Option<&Entity<SourceEditorView>> {
        self.active_editor()
    }

    #[cfg(test)]
    pub fn detached_preview(&self) -> Option<&Entity<PreviewView>> {
        self.detached.as_ref().map(|(_, view)| view)
    }

    fn rebuild_catalog_trees(&mut self, cx: &mut Context<Self>) {
        self.rebuild_tree(SidebarPanel::Navigation, cx);
        self.rebuild_tree(SidebarPanel::Modules, cx);
    }

    /// Reads a panel's tree again, its branches open or closed as they were.
    fn rebuild_tree(&mut self, panel: SidebarPanel, cx: &mut Context<Self>) {
        let engine = &self.app.read(cx).engine;
        let nodes = match panel {
            SidebarPanel::Navigation => sidebar::navigation(engine),
            SidebarPanel::Modules => sidebar::families(engine),
        };
        self.app.update(cx, |app, _| {
            app.engine
                .resolve_expansion(panel, &sidebar::branches(&nodes));
        });
        match panel {
            SidebarPanel::Navigation => self.nav_nodes = nodes,
            SidebarPanel::Modules => self.family_nodes = nodes,
        }
        self.show_tree(panel, cx);
        if let Some(file) = self.pending_follow(panel).clone() {
            if self.reveal_in_tree(panel, &file, cx) {
                *self.pending_follow(panel) = None;
            }
        }
    }

    fn pending_follow(&mut self, panel: SidebarPanel) -> &mut Option<PathBuf> {
        match panel {
            SidebarPanel::Navigation => &mut self.nav_follow,
            SidebarPanel::Modules => &mut self.families_follow,
        }
    }

    /// With `[sidebar] follow_active`, reveals the active page or image in Files, Navigation and
    /// Modules when it is not the file they last followed, without taking focus.
    fn follow_in_sidebar(&mut self, cx: &mut Context<Self>) {
        let file = {
            let engine = &self.app.read(cx).engine;
            if !engine.settings().sidebar.follow_active {
                return;
            }
            match engine.active_item() {
                Some(TabItem::Document(id)) => engine.document(id).map(|document| &document.path),
                Some(TabItem::Image(id)) => engine.image(id).map(|image| &image.path),
                None => None,
            }
            .cloned()
        };
        let Some(file) = file else {
            return;
        };
        if self.followed.as_ref() == Some(&file) {
            return;
        }
        self.followed = Some(file.clone());
        // Deferred: a click in Files opens the file while Files is being updated.
        let files = self.files.clone();
        let revealed = file.clone();
        cx.defer(move |cx| {
            files.update(cx, |files, cx| files.reveal(&revealed, cx));
        });
        for panel in [SidebarPanel::Navigation, SidebarPanel::Modules] {
            let found = self.reveal_in_tree(panel, &file, cx);
            *self.pending_follow(panel) = (!found).then(|| file.clone());
        }
    }

    /// Selects the row of `panel` that opens `file`, keeping the selected row when it does,
    /// opening the branches above it and scrolling it into view. Without such a row the
    /// selection is cleared and the answer is false.
    fn reveal_in_tree(&mut self, panel: SidebarPanel, file: &Path, cx: &mut Context<Self>) -> bool {
        let (state, nodes) = match panel {
            SidebarPanel::Navigation => (self.navigation.clone(), &self.nav_nodes),
            SidebarPanel::Modules => (self.families.clone(), &self.family_nodes),
        };
        let selected = state
            .read(cx)
            .selected_item()
            .map(|item| item.id.to_string());
        let kept = selected
            .as_deref()
            .filter(|id| sidebar::opens_file(id, file));
        let ids = match kept {
            Some(id) => sidebar::path_to(nodes, id),
            None => sidebar::path_to_file(nodes, file),
        };
        let Some(ids) = ids else {
            state.update(cx, |tree, cx| tree.set_selected_index(None, cx));
            return false;
        };
        let branches: Vec<&str> = ids[..ids.len() - 1]
            .iter()
            .map(|id| sidebar::branch_key(id))
            .collect();
        self.app.update(cx, |app, _| {
            app.engine.open_branches(panel, &branches);
        });
        let items = sidebar::tree_items(nodes, &self.app.read(cx).engine, panel);
        let moved = kept.is_none();
        state.update(cx, |tree, cx| {
            tree.set_items(items, cx);
            let index = ids.last().and_then(|id| tree.index_of(&id.into()));
            tree.set_selected_index(index, cx);
            if let (Some(index), true) = (index, moved) {
                tree.scroll_to_item(index, gpui::ScrollStrategy::Center);
            }
        });
        true
    }

    /// Records the branches the user opens and closes in `tree`, a panel's.
    fn record_expansion(
        tree: &Entity<TreeState>,
        panel: SidebarPanel,
        cx: &mut Context<Self>,
    ) -> Subscription {
        cx.subscribe(tree, move |this, _, event: &TreeEvent, cx| {
            let (id, expanded) = match event {
                TreeEvent::Expanded(id) => (id, true),
                TreeEvent::Collapsed(id) => (id, false),
            };
            this.app.update(cx, |app, _| {
                app.engine
                    .set_branch_expanded(panel, sidebar::branch_key(id), expanded);
            });
        })
    }

    /// Shows `panel`'s rows as last built, each branch open or closed as the engine has it,
    /// keeping the selected row, or the nearest row above it still shown.
    fn show_tree(&mut self, panel: SidebarPanel, cx: &mut Context<Self>) {
        let (state, nodes) = match panel {
            SidebarPanel::Navigation => (self.navigation.clone(), &self.nav_nodes),
            SidebarPanel::Modules => (self.families.clone(), &self.family_nodes),
        };
        let items = sidebar::tree_items(nodes, &self.app.read(cx).engine, panel);
        let selected = state
            .read(cx)
            .selected_item()
            .map(|item| item.id.to_string());
        let path = selected.and_then(|id| sidebar::path_to(nodes, &id));
        state.update(cx, |tree, cx| {
            tree.set_items(items, cx);
            let shown = path
                .iter()
                .flatten()
                .rev()
                .find_map(|id| tree.index_of(&id.into()));
            tree.set_selected_index(shown, cx);
        });
    }

    /// Defers the outline and problems until no edit has arrived for [`SETTLE`].
    fn settle_later(&mut self, cx: &mut Context<Self>) {
        self.unsettled = true;
        self._settle = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SETTLE).await;
            let _ = this.update(cx, |this, cx| {
                this.unsettled = false;
                cx.notify();
            });
        }));
    }

    /// The Problems panel's rows, from the problems the engine keeps that the filter lets
    /// through, and what the filter bar offers.
    fn show_problems(&mut self, cx: &mut Context<Self>) {
        let (items, shown, count, facets) = {
            let engine = &self.app.read(cx).engine;
            let (items, shown) = sidebar::problems(engine, engine.roots(), &self.problem_filter);
            let facets = sidebar::problem_facets(engine, &self.problem_filter);
            (items, shown, engine.problem_count(), facets)
        };
        self.problem_count = count;
        self.problems_shown = shown;
        self.problem_facets = facets;
        self.problems
            .update(cx, |tree, cx| tree.set_items(items, cx));
        cx.notify();
    }

    /// Shows the Problems panel with `filter`, as a count in the Quality overview does.
    pub(crate) fn filter_problems(
        &mut self,
        filter: adoc_engine::ProblemFilter,
        cx: &mut Context<Self>,
    ) {
        self.problem_filter = filter;
        self.sidebar_tab = SidebarTab::Problems;
        self.show_problems(cx);
    }

    /// Changes the Problems filter with `change`, from the filter bar.
    fn change_problem_filter(
        &mut self,
        change: impl FnOnce(&mut adoc_engine::ProblemFilter),
        cx: &mut Context<Self>,
    ) {
        change(&mut self.problem_filter);
        self.show_problems(cx);
    }

    /// The Quality overview again, from the engine's kept audit, if it is shown; else when it
    /// next is, so a change to the audit puts the report together only for a reader.
    fn show_quality(&mut self, cx: &mut Context<Self>) {
        if self.sidebar_tab == SidebarTab::Quality {
            self.quality = crate::quality_view::Overview::of(&self.app.read(cx).engine);
            self.quality_outdated = false;
            cx.notify();
        } else {
            self.quality_outdated = true;
        }
    }

    /// Runs the audit (Run Audit) and shows the Quality overview.
    pub(crate) fn run_audit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.invoke(ids::QUALITY_RUN_AUDIT, CommandArgs::None, window, cx);
        self.sidebar_tab = SidebarTab::Quality;
        self.show_quality(cx);
    }

    fn on_run_audit(&mut self, _: &RunAudit, window: &mut Window, cx: &mut Context<Self>) {
        self.run_audit(window, cx);
    }

    /// The Problems panel: its filter bar, then the problems it lets through.
    fn render_problems(&mut self, cx: &mut Context<Self>) -> gpui::AnyElement {
        v_flex()
            .size_full()
            .child(self.render_problem_filter(cx))
            .child(div().flex_1().min_h_0().child(self.render_tree(
                &self.problems.clone(),
                "problems",
                cx,
            )))
            .into_any_element()
    }

    /// The Problems filter bar: a menu of what to filter by, then a button for each choice
    /// made, which clears it, and how many problems are shown.
    fn render_problem_filter(&self, cx: &mut Context<Self>) -> impl IntoElement {
        use adoc_engine::ProblemFilter;
        let facets = self.problem_facets.clone();
        let filter = self.problem_filter.clone();
        let view = cx.weak_entity();
        let choose = move |label: String,
                           checked: bool,
                           change: Box<dyn Fn(&mut ProblemFilter)>|
              -> PopupMenuItem {
            let view = view.clone();
            PopupMenuItem::new(label)
                .checked(checked)
                .on_click(move |_, _, cx| {
                    if let Some(view) = view.upgrade() {
                        view.update(cx, |view, cx| view.change_problem_filter(&change, cx));
                    }
                })
        };
        let menu_filter = filter.clone();
        let menu = Button::new("problems-filter")
            .label("Filter ▾")
            .xsmall()
            .ghost()
            .dropdown_menu(move |mut menu, _, _| {
                let filter = &menu_filter;
                menu = menu.label("Severity");
                for severity in facets.severities.clone() {
                    let on = filter.severity == Some(severity);
                    menu = menu.item(choose(
                        sidebar::severity_label(severity).to_owned(),
                        on,
                        Box::new(move |filter| {
                            filter.severity = (!on).then_some(severity);
                        }),
                    ));
                }
                menu = menu.separator().label("Code or rule");
                for code in facets.codes.clone() {
                    let on = filter.code == Some(code);
                    menu = menu.item(choose(
                        code.as_str().to_owned(),
                        on,
                        Box::new(move |filter| filter.code = (!on).then_some(code)),
                    ));
                }
                if !facets.versions.is_empty() {
                    menu = menu.separator().label("Component version");
                }
                for (component, version) in facets.versions.clone() {
                    let on = filter.component.as_ref() == Some(&component)
                        && filter.version.as_ref() == Some(&version);
                    let label = sidebar::version_label(&component, version.as_deref());
                    menu = menu.item(choose(
                        label,
                        on,
                        Box::new(move |filter| {
                            filter.component = (!on).then(|| component.clone());
                            filter.version = (!on).then(|| version.clone());
                            filter.module = None;
                        }),
                    ));
                }
                if !facets.modules.is_empty() {
                    menu = menu.separator().label("Module");
                }
                for module in facets.modules.clone() {
                    let on = filter.module.as_ref() == Some(&module);
                    menu = menu.item(choose(
                        module.clone(),
                        on,
                        Box::new(move |filter| filter.module = (!on).then(|| module.clone())),
                    ));
                }
                menu
            });
        // Each choice's label, and how clearing it changes the filter.
        type Clear = fn(&mut ProblemFilter);
        let mut chips: Vec<(String, Clear)> = Vec::new();
        if let Some(severity) = filter.severity {
            chips.push((sidebar::severity_label(severity).to_owned(), |filter| {
                filter.severity = None;
            }));
        }
        if let Some(code) = filter.code {
            chips.push((code.as_str().to_owned(), |filter| filter.code = None));
        }
        if let Some(component) = &filter.component {
            let version = filter.version.clone().flatten();
            chips.push((
                sidebar::version_label(component, version.as_deref()),
                |filter| {
                    filter.component = None;
                    filter.version = None;
                },
            ));
        }
        if let Some(module) = &filter.module {
            chips.push((format!("Module {module}"), |filter| filter.module = None));
        }
        h_flex()
            .flex_wrap()
            .gap_1()
            .px_1()
            .py_0p5()
            .text_xs()
            .child(menu)
            .children(
                chips
                    .into_iter()
                    .enumerate()
                    .map(|(index, (label, clear))| {
                        Button::new(("problems-filter-clear", index))
                            .debug_selector(move || format!("problems-filter-clear-{index}"))
                            .label(format!("{label} ×"))
                            .xsmall()
                            .ghost()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.change_problem_filter(clear, cx);
                            }))
                    }),
            )
            .when(!filter.is_empty(), |bar| {
                bar.child(
                    div()
                        .text_color(cx.theme().muted_foreground)
                        .child(format!("{} of {}", self.problems_shown, self.problem_count)),
                )
            })
    }

    /// The rows `panel` shows, each indented two spaces a level, with `+` after an open branch
    /// and `-` after a closed one.
    #[cfg(test)]
    pub fn tree_rows_for_test(&self, panel: SidebarPanel, cx: &App) -> Vec<String> {
        let state = match panel {
            SidebarPanel::Navigation => &self.navigation,
            SidebarPanel::Modules => &self.families,
        }
        .read(cx);
        (0..)
            .map_while(|ix| state.entry(ix))
            .map(|entry| {
                let mark = match (entry.is_folder(), entry.is_expanded()) {
                    (false, _) => "",
                    (true, true) => " +",
                    (true, false) => " -",
                };
                format!("{}{}{mark}", "  ".repeat(entry.depth()), entry.item().label)
            })
            .collect()
    }

    /// The position among the rows shown of the row selected in `panel`.
    #[cfg(test)]
    pub fn selected_index_for_test(&self, panel: SidebarPanel, cx: &App) -> Option<usize> {
        let state = match panel {
            SidebarPanel::Navigation => &self.navigation,
            SidebarPanel::Modules => &self.families,
        }
        .read(cx);
        let selected = state.selected_item()?.id.clone();
        (0..)
            .map_while(|ix| state.entry(ix))
            .position(|entry| entry.item().id == selected)
    }

    /// The label of the row selected in `panel`.
    #[cfg(test)]
    pub fn selected_row_for_test(&self, panel: SidebarPanel, cx: &App) -> Option<String> {
        let state = match panel {
            SidebarPanel::Navigation => &self.navigation,
            SidebarPanel::Modules => &self.families,
        }
        .read(cx);
        state.selected_item().map(|item| item.label.to_string())
    }

    /// Shows the Files panel and hands it over.
    #[cfg(test)]
    pub fn show_files_for_test(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Entity<crate::files_view::FilesView> {
        self.sidebar_tab = SidebarTab::Files;
        cx.notify();
        self.files.clone()
    }

    /// Shows the Modules panel.
    #[cfg(test)]
    pub fn show_modules_for_test(&mut self, cx: &mut Context<Self>) {
        self.sidebar_tab = SidebarTab::Families;
        cx.notify();
    }

    /// The labels of the Problems panel's rows, in order, every file's open.
    #[cfg(test)]
    pub fn problem_rows_for_test(&self, cx: &App) -> Vec<String> {
        let state = self.problems.read(cx);
        (0..)
            .map_while(|ix| state.entry(ix))
            .map(|entry| entry.item().label.to_string())
            .collect()
    }

    /// Shows the Session panel.
    #[cfg(test)]
    pub fn show_session_for_test(&mut self, cx: &mut Context<Self>) {
        self.sidebar_tab = SidebarTab::Session;
        cx.notify();
    }

    /// Shows the Problems panel.
    #[cfg(test)]
    pub fn show_problems_for_test(&mut self, cx: &mut Context<Self>) {
        self.sidebar_tab = SidebarTab::Problems;
        cx.notify();
    }

    /// The Problems panel's rows, in order, every file's open: each problem with the file it is
    /// in, the files' own rows left out.
    #[cfg(test)]
    pub fn problem_entries_for_test(&self, cx: &App) -> Vec<(String, String)> {
        let state = self.problems.read(cx);
        let mut file = String::new();
        let mut entries = Vec::new();
        for entry in (0..).map_while(|ix| state.entry(ix)) {
            let label = entry.item().label.to_string();
            if entry.is_folder() {
                file = label;
            } else {
                entries.push((file.clone(), label));
            }
        }
        entries
    }

    /// Shows the Quality overview.
    #[cfg(test)]
    pub fn show_quality_for_test(&mut self, cx: &mut Context<Self>) {
        self.sidebar_tab = SidebarTab::Quality;
        self.show_quality(cx);
    }

    /// The Quality overview as last built.
    #[cfg(test)]
    pub fn quality_for_test(&self) -> &crate::quality_view::Overview {
        &self.quality
    }

    /// The Problems filter, and whether the Problems panel is shown.
    #[cfg(test)]
    pub fn problem_filter_for_test(&self) -> (&adoc_engine::ProblemFilter, bool) {
        (
            &self.problem_filter,
            self.sidebar_tab == SidebarTab::Problems,
        )
    }

    /// The labels of the Changes panel's rows, in order.
    #[cfg(test)]
    pub fn changes_for_test(&mut self, cx: &mut Context<Self>) -> Vec<String> {
        sidebar::change_rows(&self.app.read(cx).engine)
            .into_iter()
            .flat_map(|(_, rows)| rows.into_iter().map(|row| row.label))
            .collect()
    }

    /// The Changes panel: Stage All and Commit…, then a row per changed file with a box to
    /// stage it; a click on its name opens it at its first change.
    fn render_changes(&mut self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let groups = self
            .change_rows
            .get_or_insert_with(|| sidebar::change_rows(&self.app.read(cx).engine))
            .clone();
        let any = groups.iter().any(|(_, rows)| !rows.is_empty());
        let staged = groups
            .iter()
            .any(|(_, rows)| rows.iter().any(|row| row.staged));
        let mut list = v_flex().gap_0p5().px_1();
        for (group, rows) in groups {
            if let Some(name) = group {
                list = list.child(
                    div()
                        .px_1()
                        .pt_1()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(name),
                );
            }
            for (index, row) in rows.into_iter().enumerate() {
                let stage_path = row.path.clone();
                let open_path = row.path.clone();
                let selector = format!("change-row-{}", row.label);
                list = list.child(
                    h_flex()
                        .debug_selector(move || selector)
                        .gap_1()
                        .text_sm()
                        .child(
                            gpui_component::checkbox::Checkbox::new((
                                gpui::SharedString::from(row.path.display().to_string()),
                                index,
                            ))
                            .checked(row.staged)
                            .on_click(cx.listener(
                                move |this, checked: &bool, window, cx| {
                                    let command = if *checked {
                                        ids::GIT_STAGE
                                    } else {
                                        ids::GIT_UNSTAGE
                                    };
                                    this.invoke(
                                        command,
                                        CommandArgs::Path(stage_path.clone()),
                                        window,
                                        cx,
                                    );
                                },
                            )),
                        )
                        .child(
                            div()
                                .id(gpui::SharedString::from(format!(
                                    "change-open-{}",
                                    row.path.display()
                                )))
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .cursor_pointer()
                                .when(row.deleted, |label| {
                                    label.text_color(cx.theme().muted_foreground).line_through()
                                })
                                .child(row.label)
                                .when(!row.deleted, |label| {
                                    label.on_click(cx.listener(move |this, _, window, cx| {
                                        this.open_first_change(&open_path, window, cx);
                                    }))
                                }),
                        ),
                );
            }
        }
        v_flex()
            .size_full()
            .gap_1()
            .child(
                h_flex()
                    .gap_1()
                    .p_1()
                    .child(
                        Button::new("stage-all")
                            .xsmall()
                            .ghost()
                            .label("Stage All")
                            .disabled(!any)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.invoke(ids::GIT_STAGE_ALL_ADOC, CommandArgs::None, window, cx);
                            })),
                    )
                    .child(
                        Button::new("commit")
                            .xsmall()
                            .label("Commit…")
                            .disabled(!staged)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_commit_dialog(String::new(), Vec::new(), window, cx);
                            })),
                    ),
            )
            .child(div().flex_1().min_h_0().child(list))
            .into_any_element()
    }

    /// Asks for a commit message, listing what will be committed and the guests who changed it
    /// in a collaboration session, each ticked to be credited, and commits (and pushes). `paths`
    /// are committed as they are saved; otherwise what is staged.
    pub fn open_commit_dialog(
        &mut self,
        message: String,
        paths: Vec<std::path::PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let files: Vec<String> = {
            let engine = &self.app.read(cx).engine;
            let roots = engine.roots();
            engine
                .changed_writer_files()
                .into_iter()
                .filter(|(path, status)| {
                    paths.contains(path) || status.index != adoc_engine::GitChange::Unmodified
                })
                .map(|(path, _)| sidebar::display_path(&path, roots))
                .collect()
        };
        let coauthors = self.app.update(cx, |app, _| {
            app.engine.prune_coauthors();
            app.engine.coauthors_for_commit(&paths)
        });
        let ticked = Rc::new(RefCell::new(vec![true; coauthors.len()]));
        let state = cx.new(|cx| {
            let mut state = gpui_component::input::TextareaState::new(window, cx);
            state.set_value(message, window, cx);
            state
        });
        let workspace = cx.weak_entity();
        window.open_dialog(cx, move |dialog, _, cx| {
            let summary = state
                .read(cx)
                .value()
                .lines()
                .next()
                .unwrap_or("")
                .chars()
                .count();
            let commit = |push: bool| {
                let (state, workspace, paths) = (state.clone(), workspace.clone(), paths.clone());
                let (coauthors, ticked) = (coauthors.clone(), ticked.clone());
                move |_: &gpui::ClickEvent, window: &mut Window, cx: &mut App| {
                    let message = state.read(cx).value().to_string();
                    let credited: Vec<adoc_engine::CoAuthor> = coauthors
                        .iter()
                        .zip(ticked.borrow().iter())
                        .filter(|(_, ticked)| **ticked)
                        .map(|(author, _)| author.clone())
                        .collect();
                    window.close_dialog(cx);
                    if let Some(workspace) = workspace.upgrade() {
                        workspace.update(cx, |workspace, cx| {
                            workspace
                                .commit(message, &paths, &credited, &coauthors, push, window, cx);
                        });
                    }
                }
            };
            let credit = (!coauthors.is_empty()).then(|| {
                v_flex()
                    .gap_1()
                    .text_sm()
                    .child(div().text_xs().child("Co-authors"))
                    .children(coauthors.iter().enumerate().map(|(index, author)| {
                        let ticked = ticked.clone();
                        let checked = ticked.borrow()[index];
                        div()
                            .debug_selector(move || format!("commit-coauthor-{index}"))
                            .child(
                                Checkbox::new(("commit-coauthor", index))
                                    .label(format!("{} <{}>", author.name, author.email))
                                    .checked(checked)
                                    .on_click(move |checked, window, _| {
                                        ticked.borrow_mut()[index] = *checked;
                                        window.refresh();
                                    }),
                            )
                    }))
            });
            dialog.title("Commit").width(px(560.)).child(
                v_flex()
                    .gap_2()
                    .child(gpui_component::input::Textarea::new(&state).h(px(120.)))
                    .child(
                        div()
                            .text_xs()
                            .text_color(if summary > 72 {
                                cx.theme().warning
                            } else {
                                cx.theme().muted_foreground
                            })
                            .child(format!("Summary: {summary} of 72 characters")),
                    )
                    .child(
                        v_flex()
                            .text_sm()
                            .children(files.iter().map(|file| div().child(file.clone()))),
                    )
                    .children(credit)
                    .child(
                        h_flex()
                            .gap_2()
                            .justify_end()
                            .child(
                                Button::new("commit-and-push")
                                    .label("Commit and Push")
                                    .on_click(commit(true)),
                            )
                            .child(
                                Button::new("commit-only")
                                    .primary()
                                    .label("Commit")
                                    .debug_selector(|| "commit-only".to_owned())
                                    .on_click(commit(false)),
                            ),
                    ),
            )
        });
    }

    /// Commits with `message`, saving and staging `paths` first and crediting `coauthors` of
    /// those `offered`, then pushes when asked. Anyone not offered, whose first edit came after
    /// the dialog listed them, is offered next time.
    #[allow(clippy::too_many_arguments)]
    pub fn commit(
        &mut self,
        message: String,
        paths: &[std::path::PathBuf],
        coauthors: &[adoc_engine::CoAuthor],
        offered: &[adoc_engine::CoAuthor],
        push: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let paths: Vec<String> = paths
            .iter()
            .map(|path| path.display().to_string())
            .collect();
        let listed = |authors: &[adoc_engine::CoAuthor]| -> Vec<serde_json::Value> {
            authors
                .iter()
                .map(|author| serde_json::json!({ "name": author.name, "email": author.email }))
                .collect()
        };
        let args = CommandArgs::Custom(serde_json::json!({
            "message": message,
            "paths": paths,
            "coauthors": listed(coauthors),
            "offered": listed(offered),
        }));
        match self.invoke(ids::GIT_COMMIT, args, window, cx) {
            Some(CommandOutcome::Committed { commit, saved }) => {
                self.committed(&commit, &saved, push, window, cx);
            }
            // A signed commit, which may wait for a passphrase or a security key: the engine
            // reports it with `GitCommitted`.
            Some(CommandOutcome::CommitStarted { .. }) => {
                self.push_after_commit = push;
                window.push_notification("Signing the commit…", cx);
            }
            _ => {}
        }
    }

    /// Says that `commit` was made, after saving `saved`, then pushes when asked.
    fn committed(
        &mut self,
        commit: &str,
        saved: &[std::path::PathBuf],
        push: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let short = &commit[..commit.len().min(7)];
        let note = if saved.is_empty() {
            format!("Committed {short}")
        } else {
            let files = if saved.len() == 1 { "file" } else { "files" };
            format!("Saved {} {files} and committed {short}", saved.len())
        };
        window.push_notification(note, cx);
        if push {
            self.invoke(ids::GIT_PUSH, CommandArgs::None, window, cx);
        }
    }

    /// The component version and branch of the active page, above the navigation tree.
    fn version_header(&self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let engine = &self.app.read(cx).engine;
        let path = engine
            .active()
            .and_then(|id| engine.document(id))
            .map(|document| document.path.clone())?;
        let badge = engine.version_badge(&path)?;
        let label = match engine.git().head_for(&path) {
            Some(head) => format!("{badge} · {head}"),
            None => badge,
        };
        Some(
            div()
                .px_2()
                .py_1()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(label)
                .into_any_element(),
        )
    }

    /// Offers the active page's other versions in the workspace, and opens the one chosen.
    fn on_open_in_version(
        &mut self,
        _: &OpenInVersion,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let engine = &self.app.read(cx).engine;
        let Some(id) = engine.active() else {
            return;
        };
        let others = engine.other_versions(id);
        if others.is_empty() {
            window.push_notification(
                "No other version of this page is in the workspace: check out its branch in \
                 another folder and add the folder to the workspace.",
                cx,
            );
            return;
        }
        let component = engine
            .document(id)
            .and_then(|document| engine.version_badge(&document.path))
            .and_then(|badge| badge.split_once('@').map(|(name, _)| name.to_owned()))
            .unwrap_or_default();
        let workspace = cx.weak_entity();
        window.open_dialog(cx, move |dialog, _, _| {
            let buttons = others.iter().enumerate().map(|(index, (version, _))| {
                let version = version.clone();
                let label = format!("{component}@{}", version.as_deref().unwrap_or("latest"));
                let workspace = workspace.clone();
                Button::new(("version", index))
                    .label(label)
                    .ghost()
                    .on_click(move |_, window, cx| {
                        window.close_dialog(cx);
                        let args = CommandArgs::Custom(serde_json::json!({
                            "document": id.get(),
                            "version": version,
                        }));
                        if let Some(workspace) = workspace.upgrade() {
                            workspace.update(cx, |workspace, cx| {
                                workspace.invoke(ids::NAVIGATE_OPEN_IN_VERSION, args, window, cx);
                            });
                        }
                    })
            });
            dialog
                .title("Open in Another Version")
                .child(v_flex().gap_1().children(buttons))
        });
    }

    /// Whether the sidebar offers the Changes panel: when a root is in a repository.
    fn has_changes_panel(&self, cx: &App) -> bool {
        !self.app.read(cx).engine.git().repositories().is_empty()
    }

    /// Opens `path` with the caret on its first change against `HEAD`.
    pub fn open_first_change(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        self.keep_busy_preview(window, cx);
        let Some(CommandOutcome::Opened(id)) = self.invoke(
            ids::DOCUMENT_BROWSE,
            CommandArgs::Path(path.to_path_buf()),
            window,
            cx,
        ) else {
            return;
        };
        let first = self
            .app
            .read(cx)
            .engine
            .hunks_now(id)
            .ok()
            .and_then(|hunks| hunks.first().map(|hunk| hunk.range.start))
            .unwrap_or(0);
        self.show_opened(
            TabItem::Document(id),
            SourceRange::new(first, first),
            window,
            cx,
        );
    }

    fn refresh_outline(&mut self, cx: &mut Context<Self>) {
        if !self.outline_stale || self.unsettled {
            return;
        }
        self.outline_stale = false;
        let items = match self.active_document(cx) {
            Some(id) => sidebar::outline(&self.app.read(cx).engine, id),
            None => Vec::new(),
        };
        self.outline
            .update(cx, |tree, cx| tree.set_items(items, cx));
    }

    /// Takes away the tab of `item`, closed or hidden, and shows the active tab. Focus in the
    /// tab goes to the active one, or to the workspace when no tab is left: a view no longer
    /// shown keeps focus otherwise, and the menus' actions, dispatched from it, reach nothing
    /// (#824).
    fn drop_tab(&mut self, item: TabItem, window: &mut Window, cx: &mut Context<Self>) {
        let mut had_focus = self
            .tabs
            .iter()
            .any(|tab| tab.item(cx) == item && tab.contains_focus(window, cx));
        if let TabItem::Document(id) = item {
            had_focus |= self.visuals.get(&id).is_some_and(|visual| {
                visual
                    .read(cx)
                    .focus_handle(cx)
                    .contains_focused(window, cx)
            });
            self.visuals.remove(&id);
            self.shown_dirty.remove(&id);
        }
        self.tabs.retain(|tab| tab.item(cx) != item);
        self.forget_released_views();
        self.follow_active(window, cx);
        if had_focus && self.app.read(cx).engine.active_item().is_none() {
            window.focus(&self.focus_handle, cx);
        }
    }

    /// Shows a tab for the engine's active document and reveals the last navigation target.
    fn follow_active(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.outline_stale = true;
        let Some(item) = self.app.read(cx).engine.active_item() else {
            self.active_tab = 0;
            return;
        };
        let index = match self.tabs.iter().position(|tab| tab.item(cx) == item) {
            Some(index) => index,
            None => {
                let tab = self.new_tab(item, window, cx);
                self.tabs.push(tab);
                self.tabs.len() - 1
            }
        };
        self.active_tab = index;
        // However the document became active, its tab is brought into view.
        self.reveal_active_tab(cx);
        self.follow_in_sidebar(cx);
        let TabItem::Document(active) = item else {
            self.focus_active_editor(window, cx);
            return;
        };

        let position = self.app.read(cx).engine.navigation_position().cloned();
        let path = self
            .app
            .read(cx)
            .engine
            .document(active)
            .map(|document| document.path.clone());
        if let Some(position) = position {
            if self.revealed.as_ref() != Some(&position) && path.as_ref() == Some(&position.path) {
                let range = SourceRange::new(position.offset, position.offset);
                if let Some(editor) = self.tabs[index].editor().cloned() {
                    editor.update(cx, |editor, cx| editor.reveal(range, window, cx));
                }
                if let Some(visual) = self.visuals.get(&active).cloned() {
                    visual.update(cx, |visual, cx| visual.go_to(position.offset, cx));
                }
                self.revealed = Some(position);
                self.focus_active_editor(window, cx);
                return;
            }
        }
        self.focus_active_editor(window, cx);
    }

    fn new_tab(&mut self, item: TabItem, window: &mut Window, cx: &mut Context<Self>) -> TabView {
        let app = self.app.clone();
        match item {
            TabItem::Document(id) => {
                let editor = cx.new(|cx| SourceEditorView::new(app, id, false, window, cx));
                self.view_subscriptions.insert(
                    editor.entity_id(),
                    cx.subscribe(&editor, Self::on_editor_event),
                );
                TabView::Editor(editor)
            }
            TabItem::Image(id) => TabView::Image(cx.new(|cx| ImageView::new(app, id, cx))),
        }
    }

    /// Shows `new` in the tab of `old`, which the engine replaced in the preview tab. The view
    /// may already have made `new` a tab of its own, at the end, when it followed the engine
    /// before this event arrived: that tab moves to the old one's place.
    fn replace_tab(
        &mut self,
        old: TabItem,
        new: TabItem,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(index) = self.tabs.iter().position(|tab| tab.item(cx) == old) else {
            return;
        };
        let tab = match self.tabs.iter().position(|tab| tab.item(cx) == new) {
            Some(made) => self.tabs.remove(made),
            None => self.new_tab(new, window, cx),
        };
        let index = index.min(self.tabs.len().saturating_sub(1));
        self.tabs[index] = tab;
        if let TabItem::Document(old) = old {
            self.visuals.remove(&old);
        }
        self.forget_released_views();
        let active = self.app.read(cx).engine.active_item();
        if let Some(active) = self
            .tabs
            .iter()
            .position(|tab| Some(tab.item(cx)) == active)
        {
            self.active_tab = active;
        }
    }

    /// Keeps the page in the preview tab open while one of its editors holds what the engine
    /// has not seen yet: IME text being composed, or source text not yet sent.
    fn keep_busy_preview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let busy = {
            let engine = &self.app.read(cx).engine;
            let Some(id) = engine
                .tab_order()
                .iter()
                .copied()
                .find(|item| engine.is_preview(*item))
                .and_then(TabItem::document)
            else {
                return;
            };
            let composing = self
                .visuals
                .get(&id)
                .is_some_and(|visual| visual.read(cx).is_composing());
            let unsent = self.tabs.iter().filter_map(TabView::editor).any(|tab| {
                let tab = tab.read(cx);
                tab.document() == id
                    && engine
                        .document(id)
                        .is_some_and(|document| document.text != tab.widget_text(cx).as_str())
            });
            (composing || unsent).then_some(id)
        };
        if let Some(id) = busy {
            self.invoke(
                ids::DOCUMENT_KEEP_OPEN,
                CommandArgs::Document(id),
                window,
                cx,
            );
        }
    }

    /// The sidebar tree a palette or menu command opens and closes: the one shown, else
    /// Navigation.
    fn shown_panel(&self) -> SidebarPanel {
        match self.sidebar_tab {
            SidebarTab::Families => SidebarPanel::Modules,
            _ => SidebarPanel::Navigation,
        }
    }

    fn on_sidebar_command(
        &mut self,
        command: adoc_engine::CommandId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let panel = self.shown_panel();
        self.invoke(command, CommandArgs::Panel(panel), window, cx);
    }

    fn on_expand_sidebar(
        &mut self,
        _: &ExpandSidebar,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.on_sidebar_command(ids::SIDEBAR_EXPAND_ALL, window, cx);
    }

    fn on_collapse_sidebar(
        &mut self,
        _: &CollapseSidebar,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.on_sidebar_command(ids::SIDEBAR_COLLAPSE_ALL, window, cx);
    }

    fn on_collapse_sidebar_level(
        &mut self,
        _: &CollapseSidebarLevel,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.on_sidebar_command(ids::SIDEBAR_COLLAPSE_ONE_LEVEL, window, cx);
    }

    fn on_reset_sidebar(&mut self, _: &ResetSidebar, window: &mut Window, cx: &mut Context<Self>) {
        self.on_sidebar_command(ids::SIDEBAR_RESET_EXPANSION, window, cx);
    }

    /// Opens the shown panel's menu at the top of its tree, as a right-click would.
    fn on_sidebar_menu(&mut self, _: &SidebarMenu, window: &mut Window, cx: &mut Context<Self>) {
        let panel = match self.sidebar_tab {
            SidebarTab::Navigation => SidebarPanel::Navigation,
            SidebarTab::Families => SidebarPanel::Modules,
            _ => return,
        };
        // The selected row's menu, as a right-click gives it; the panel's with none selected.
        let selected = match panel {
            SidebarPanel::Navigation => &self.navigation,
            SidebarPanel::Modules => &self.families,
        }
        .read(cx)
        .selected_item()
        .map(|item| item.id.to_string());
        let app = self.app.clone();
        let workspace = cx.weak_entity();
        // Built once this update is over: a row's menu reads the workspace.
        window.defer(cx, move |window, cx| {
            let menu = {
                let workspace = workspace.clone();
                gpui_component::menu::PopupMenu::build(window, cx, move |menu, _, cx| {
                    match &selected {
                        Some(id) => {
                            file_actions::sidebar_row_menu(menu, panel, id, &workspace, &app, cx)
                        }
                        None => expansion_menu(menu, panel, &app, cx),
                    }
                })
            };
            let _ = workspace.update(cx, |this, cx| {
                let closed =
                    cx.subscribe_in(&menu, window, |this, _, _: &gpui::DismissEvent, _, cx| {
                        this.sidebar_menu = None;
                        cx.notify();
                    });
                menu.read(cx).focus_handle(cx).focus(window, cx);
                this.sidebar_menu = Some((panel, menu, closed));
                cx.notify();
            });
        });
    }

    /// Shows the active document or image in the Files panel, without moving focus from it.
    fn on_reveal_in_files(
        &mut self,
        _: &RevealInFiles,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(path) = self.active_item_path(cx) else {
            return;
        };
        if self.files.update(cx, |files, cx| files.reveal(&path, cx)) {
            self.sidebar_tab = SidebarTab::Files;
            cx.notify();
        } else {
            crate::files_view::outside_roots(&path, window, cx);
        }
    }

    fn on_keep_open(&mut self, _: &KeepOpen, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(item) = self.active_item(cx) {
            self.invoke(ids::DOCUMENT_KEEP_OPEN, item_args(item), window, cx);
        }
    }

    fn on_pin_tab(&mut self, _: &PinTab, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(item) = self.active_item(cx) {
            self.invoke(ids::DOCUMENT_PIN_TAB, item_args(item), window, cx);
        }
    }

    fn on_unpin_tab(&mut self, _: &UnpinTab, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(item) = self.active_item(cx) {
            self.invoke(ids::DOCUMENT_UNPIN_TAB, item_args(item), window, cx);
        }
    }

    /// The file a tab shows, unless it is an untitled page with none.
    fn tab_path(&self, item: TabItem, cx: &App) -> Option<PathBuf> {
        let engine = &self.app.read(cx).engine;
        match item {
            TabItem::Document(id) => engine
                .document(id)
                .filter(|document| !document.untitled)
                .map(|document| document.path.clone()),
            TabItem::Image(id) => engine.image(id).map(|image| image.path.clone()),
        }
    }

    /// A tab's file relative to the workspace folder that holds it, as the Files panel copies it.
    fn tab_relative_path(&self, item: TabItem, cx: &App) -> Option<PathBuf> {
        let path = self.tab_path(item, cx)?;
        let engine = &self.app.read(cx).engine;
        engine
            .roots()
            .iter()
            .find_map(|root| path.strip_prefix(root).ok())
            .map(Path::to_path_buf)
    }

    /// Copies the file a tab shows to the clipboard, in full or relative to its folder.
    pub(crate) fn copy_tab_path(&self, item: TabItem, relative: bool, cx: &mut App) {
        let path = if relative {
            self.tab_relative_path(item, cx)
        } else {
            self.tab_path(item, cx)
        };
        if let Some(path) = path {
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(path.display().to_string()));
        }
    }

    /// Whether the Navigation panel has a row that opens the page a tab shows.
    pub(crate) fn can_reveal_in_navigation(&self, item: TabItem, cx: &App) -> bool {
        item.document().is_some()
            && self
                .tab_path(item, cx)
                .is_some_and(|path| sidebar::path_to_file(&self.nav_nodes, &path).is_some())
    }

    /// Shows the Navigation panel with the row that opens a tab's page selected; false, changing
    /// nothing, without one.
    pub(crate) fn reveal_tab_in_navigation(
        &mut self,
        item: TabItem,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.can_reveal_in_navigation(item, cx) {
            return false;
        }
        let Some(path) = self.tab_path(item, cx) else {
            return false;
        };
        let found = self.reveal_in_tree(SidebarPanel::Navigation, &path, cx);
        if found {
            self.sidebar_tab = SidebarTab::Navigation;
            cx.notify();
        }
        found
    }

    fn on_reload_image(&mut self, _: &ReloadImage, window: &mut Window, cx: &mut Context<Self>) {
        self.invoke(ids::IMAGE_RELOAD, CommandArgs::None, window, cx);
    }

    /// Hands a zoom command chosen from a menu or the palette to the active image's viewer,
    /// when focus is not in it to take it first.
    fn zoom_active_image(
        &mut self,
        action: Box<dyn gpui::Action>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(TabView::Image(image)) = self.tabs.get(self.active_tab).cloned() {
            let focus = image.read(cx).focus_handle(cx);
            window.focus(&focus, cx);
            window.defer(cx, move |window, cx| window.dispatch_action(action, cx));
        }
    }

    /// The documents of the tabs, in order: images are left out.
    #[cfg(test)]
    pub fn tab_documents(&self, cx: &App) -> Vec<DocumentId> {
        self.tab_items(cx)
            .into_iter()
            .filter_map(TabItem::document)
            .collect()
    }

    /// What the tab strip shows, in order.
    #[cfg(test)]
    pub fn tab_items(&self, cx: &App) -> Vec<TabItem> {
        self.app.read(cx).engine.tab_order().to_vec()
    }

    /// The viewer of the active tab, when it shows an image.
    #[cfg(test)]
    pub fn active_image_view(&self) -> Option<&Entity<ImageView>> {
        match self.tabs.get(self.active_tab) {
            Some(TabView::Image(image)) => Some(image),
            _ => None,
        }
    }

    /// How many tabs the strip shows.
    #[cfg(test)]
    pub fn tab_count(&self, cx: &App) -> usize {
        self.app.read(cx).engine.tab_order().len()
    }

    #[cfg(test)]
    pub fn preview(&self) -> &Entity<PreviewView> {
        &self.preview
    }

    fn active_editor(&self) -> Option<&Entity<SourceEditorView>> {
        self.tabs.get(self.active_tab).and_then(TabView::editor)
    }

    fn active_document(&self, cx: &App) -> Option<DocumentId> {
        self.active_editor()
            .map(|editor| editor.read(cx).document())
    }

    /// What the active tab shows.
    fn active_item(&self, cx: &App) -> Option<TabItem> {
        self.tabs.get(self.active_tab).map(|tab| tab.item(cx))
    }

    /// The file the active tab shows, a page's or an image's.
    fn active_item_path(&self, cx: &App) -> Option<std::path::PathBuf> {
        let engine = &self.app.read(cx).engine;
        match self.active_item(cx)? {
            TabItem::Document(id) => engine.document(id).map(|document| document.path.clone()),
            TabItem::Image(id) => engine.image(id).map(|image| image.path.clone()),
        }
    }

    /// A tab's file name, as its tab shows it.
    fn item_name(&self, item: TabItem, cx: &App) -> String {
        let engine = &self.app.read(cx).engine;
        let path = match item {
            TabItem::Document(id) => engine.document(id).map(|document| &document.path),
            TabItem::Image(id) => engine.image(id).map(|image| &image.path),
        };
        path.and_then(|path| path.file_name())
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default()
    }

    fn document_name(&self, id: DocumentId, cx: &App) -> String {
        let engine = &self.app.read(cx).engine;
        let name = engine
            .document(id)
            .and_then(|document| document.path.file_name())
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "document".to_owned());
        // A guest's tab is the host's file, never one of this computer's.
        if matches!(
            engine.shared_file(id),
            Some((_, _, adoc_engine::SharedRole::Guest { .. }))
        ) {
            format!("{name} (shared)")
        } else {
            name
        }
    }

    // --- settings and theme ------------------------------------------------------------------

    fn warn_about_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let found = settings_warnings(&self.app.read(cx).engine);
        // Each once: the settings are read again at every change in the settings window.
        let warnings: Vec<String> = found
            .iter()
            .filter(|warning| !self.settings_warnings.contains(warning))
            .cloned()
            .collect();
        self.settings_warnings = found;
        if warnings.is_empty() {
            return;
        }
        // After the current update: while the window is being opened it has no root yet.
        cx.defer_in(window, move |_, window, cx| {
            for warning in warnings {
                window.push_notification(warning, cx);
            }
        });
    }

    /// Says, once for the folder, that its Antora components have no playbook, so what a site
    /// sets there (such as `experimental`, which `kbd:[…]` needs) is not applied (#600).
    fn show_playbook_notice(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.app.read(cx).engine.playbook_notice() else {
            return;
        };
        if self.playbook_notice_shown.as_ref() == Some(&root) {
            return;
        }
        self.playbook_notice_shown = Some(root.clone());
        let name = root.file_name().map_or_else(
            || root.display().to_string(),
            |name| name.to_string_lossy().into_owned(),
        );
        let app = self.app.clone();
        window.push_notification(
            Notification::info(format!(
                "No antora-playbook.yml was found in {name}, so attributes a site sets in its \
                 playbook, such as experimental, are not applied. To use them, open the folder \
                 that holds the playbook."
            ))
            .title("No Antora playbook")
            .action(move |_, _, cx| {
                let (app, notification) = (app.clone(), cx.entity());
                Button::new("playbook-notice-dismiss")
                    .small()
                    .label("Don't Show Again")
                    .debug_selector(|| "playbook-notice-dismiss".to_owned())
                    .on_click(move |_, window, cx| {
                        app.update(cx, |app, _| app.engine.dismiss_playbook_notice());
                        notification.update(cx, |notification, cx| {
                            notification.dismiss(window, cx);
                        });
                    })
            }),
            cx,
        );
    }

    fn reload_settings_if_edited(&mut self, id: DocumentId, cx: &mut Context<Self>) {
        let is_settings = {
            let engine = &self.app.read(cx).engine;
            let path = engine.document(id).map(|document| document.path.clone());
            let settings = engine.settings();
            path.is_some_and(|path| {
                Some(path.as_path()) == settings.user_file()
                    || Some(path.as_path()) == settings.workspace_file()
            })
        };
        if is_settings {
            self.app.update(cx, |app, cx| {
                let _ = app.invoke(ids::SETTINGS_RELOAD, CommandArgs::None, cx);
            });
        }
    }

    // --- operations used by other views ------------------------------------------------------

    pub(crate) fn invoke(
        &mut self,
        command: adoc_engine::CommandId,
        args: CommandArgs,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<CommandOutcome> {
        let outcome = self.app.update(cx, |app, cx| app.invoke(command, args, cx));
        match outcome {
            Ok(outcome) => Some(outcome),
            Err(adoc_engine::EngineError::SaveConflict { path }) => {
                self.offer_save_conflict(&path, window, cx);
                None
            }
            // Reported by the window, through `EngineEvent::CommandFailed`.
            Err(_) => None,
        }
    }

    /// Asks what to do about a page that changed on disk since it was opened or saved: take the
    /// file's version (an undoable edit), or write the buffer's over it.
    fn offer_save_conflict(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.app.read(cx).engine.document_for_path(path) else {
            return;
        };
        let name = self.document_name(id, cx);
        let workspace = cx.entity().downgrade();
        window.open_dialog(cx, move |dialog, _, _| {
            let choice = |selector: &'static str, label: &'static str, command| {
                let workspace = workspace.clone();
                Button::new(selector)
                    .label(label)
                    .debug_selector(move || selector.to_owned())
                    .on_click(move |_, window, cx| {
                        window.close_dialog(cx);
                        if let Some(workspace) = workspace.upgrade() {
                            workspace.update(cx, |workspace, cx| {
                                workspace.invoke(command, CommandArgs::Document(id), window, cx);
                            });
                        }
                    })
            };
            dialog.title(format!("{name} changed on disk")).child(
                v_flex()
                    .gap_3()
                    .child(
                        "It changed since you opened or last saved it. Reload it to take \
                             the version on disk (Undo brings your edits back), or overwrite it \
                             with yours.",
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .justify_end()
                            .child(choice(
                                "save-conflict-reload",
                                "Reload from Disk",
                                ids::DOCUMENT_RELOAD,
                            ))
                            .child(
                                choice(
                                    "save-conflict-overwrite",
                                    "Overwrite",
                                    ids::DOCUMENT_OVERWRITE,
                                )
                                .danger(),
                            ),
                    ),
            )
        });
    }

    fn open_folder(
        &mut self,
        folder: std::path::PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.invoke(
            ids::WORKSPACE_OPEN_FOLDER,
            CommandArgs::Path(folder),
            window,
            cx,
        );
    }

    /// Opens `paths` handed over by the system: a folder as the workspace, and files in tabs,
    /// opening the workspace the first belongs to when no folder is open.
    pub(crate) fn open_paths(
        &mut self,
        paths: Vec<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let launch = adoc_engine::launch_targets(paths);
        let folder_given = launch.files.is_empty();
        if let Some(folder) = launch.folder {
            if folder_given || self.app.read(cx).engine.roots().is_empty() {
                self.open_folder(folder, window, cx);
            }
        }
        for file in launch.files {
            self.open_at(
                &file,
                SourceRange::default(),
                OpenDisposition::Persistent,
                window,
                cx,
            );
        }
    }

    /// Opens `path` as `disposition` says and selects `range` in it: a page in a source tab, an
    /// image in an image tab, as the engine decides. Browsing shows it in the preview tab.
    pub fn open_at(
        &mut self,
        path: &Path,
        range: SourceRange,
        disposition: OpenDisposition,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<TabItem> {
        let command = match disposition {
            OpenDisposition::Persistent => ids::DOCUMENT_OPEN,
            OpenDisposition::Preview => {
                self.keep_busy_preview(window, cx);
                ids::DOCUMENT_BROWSE
            }
        };
        let item = match self.invoke(command, CommandArgs::Path(path.to_path_buf()), window, cx)? {
            CommandOutcome::Opened(id) => TabItem::Document(id),
            CommandOutcome::OpenedImage(id) => TabItem::Image(id),
            _ => return None,
        };
        self.show_opened(item, range, window, cx);
        Some(item)
    }

    /// Shows `item`, just opened, as the active tab, with `range` selected in a page.
    fn show_opened(
        &mut self,
        item: TabItem,
        range: SourceRange,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.app.update(cx, |app, cx| {
            app.engine.activate(item);
            app.drain(cx);
        });
        self.follow_active(window, cx);
        let TabItem::Document(id) = item else {
            return;
        };
        if let Some(editor) = self.active_editor().cloned() {
            editor.update(cx, |editor, cx| editor.reveal(range, window, cx));
        }
        if let Some(visual) = self.visuals.get(&id).cloned() {
            visual.update(cx, |visual, cx| visual.go_to(range.start, cx));
            self.focus_active_editor(window, cx);
        }
    }

    /// Shows a multi-file change for confirmation; applying it is one undo step.
    pub fn show_preview(
        &mut self,
        preview: EditPreview,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show_preview_then(preview, |_| {}, window, cx);
    }

    /// Shows a multi-file change for confirmation as [`WorkspaceView::show_preview`] does,
    /// calling `applied_then` once it has been applied.
    pub fn show_preview_then(
        &mut self,
        preview: EditPreview,
        applied_then: impl Fn(&mut App) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let applied_then = Rc::new(applied_then);
        let app = self.app.clone();
        let roots = app.read(cx).engine.roots().to_vec();
        let id = preview.id;
        let applied = Rc::new(Cell::new(false));
        let mut lines: Vec<SharedString> = Vec::new();
        for file_move in &preview.moves {
            lines.push(
                format!(
                    "Move {} → {}",
                    sidebar::display_path(&file_move.from, &roots),
                    sidebar::display_path(&file_move.to, &roots)
                )
                .into(),
            );
        }
        for file in &preview.edits {
            // The text the edits were computed against, which for an open page is its buffer,
            // not the file on disk.
            let text = &file.base;
            let index = LineIndex::new(text);
            for edit in &file.edits {
                let (line, _) = index.line_column(edit.range.start);
                let old = text.get(edit.range.start..edit.range.end).unwrap_or("");
                lines.push(
                    format!(
                        "{}:{}  {old} → {}",
                        sidebar::display_path(&file.path, &roots),
                        line + 1,
                        edit.replacement
                    )
                    .into(),
                );
            }
        }
        let title: SharedString = preview.title.into();
        window.open_alert_dialog(cx, move |dialog, _, cx| {
            let app_ok = app.clone();
            let app_close = app.clone();
            let applied_ok = applied.clone();
            let applied_close = applied.clone();
            let applied_then = applied_then.clone();
            dialog
                .title(title.clone())
                .width(px(720.))
                .child(
                    v_flex()
                        .id("preview-lines")
                        .max_h(px(420.))
                        .overflow_y_scroll()
                        .gap_1()
                        .text_sm()
                        .font_family(cx.theme().mono_font_family.clone())
                        .children(lines.iter().cloned())
                        .when(lines.is_empty(), |list| list.child("Nothing to change.")),
                )
                .confirm()
                .ok_text("Apply")
                .on_ok(move |_, _, cx| {
                    let result = app_ok.update(cx, |app, cx| {
                        app.invoke(
                            ids::WORKSPACE_APPLY_PREVIEW,
                            CommandArgs::Custom(serde_json::json!({ "preview_id": id.get() })),
                            cx,
                        )
                    });
                    applied_ok.set(true);
                    // A failure is reported by the window.
                    if result.is_ok() {
                        applied_then(cx);
                    }
                    true
                })
                .on_close(move |_, _, cx| {
                    if !applied_close.get() {
                        app_close.update(cx, |app, _| app.engine.discard_preview(id));
                    }
                })
        });
    }

    // --- actions -----------------------------------------------------------------------------

    fn on_open_folder(&mut self, _: &OpenFolder, window: &mut Window, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Open Folder".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let picked = pickers::paths(paths.await);
            this.update_in(cx, |this, window, cx| {
                this.folder_picked(picked, window, cx)
            })
            .ok()
        })
        .detach();
    }

    /// Opens the folder the picker gave, or, when it could not open, asks for the folder's
    /// path as text (#824).
    pub(crate) fn folder_picked(
        &mut self,
        picked: Picked<Vec<PathBuf>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match picked {
            Picked::Chosen(folders) => {
                if let Some(folder) = folders.into_iter().next() {
                    self.open_folder(folder, window, cx);
                }
            }
            Picked::Cancelled => {}
            Picked::Failed(problem) => self.type_folder_path(problem, window, cx),
        }
    }

    /// Asks for the path of the folder to open, saying why the picker could not.
    fn type_folder_path(&mut self, problem: String, window: &mut Window, cx: &mut Context<Self>) {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Folder"));
        let first = input.clone();
        let workspace = cx.weak_entity();
        window.open_alert_dialog(cx, move |dialog, _, _| {
            let input = input.clone();
            let workspace = workspace.clone();
            dialog
                .title("Open Folder")
                .width(px(640.))
                .child(
                    v_flex()
                        .gap_2()
                        .debug_selector(|| "open-folder-typed".to_owned())
                        .child(problem.clone())
                        .child("Type the path of the folder to open instead.")
                        .child(Input::new(&input)),
                )
                .confirm()
                .ok_text("Open")
                .on_ok(move |_, window, cx| {
                    let typed = input.read(cx).value().to_string();
                    let Some(folder) = pickers::typed_path(&typed, std::env::home_dir().as_deref())
                    else {
                        return false;
                    };
                    if let Some(workspace) = workspace.upgrade() {
                        workspace.update(cx, |workspace, cx| {
                            workspace.open_folder(folder, window, cx);
                        });
                    }
                    true
                })
        });
        first.update(cx, |input, cx| input.focus(window, cx));
    }

    fn on_open_file(&mut self, _: &OpenFile, window: &mut Window, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Open".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let files = pickers::chosen(pickers::paths(paths.await), cx)?;
            this.update_in(cx, |this, window, cx| {
                for file in files {
                    this.open_at(
                        &file,
                        SourceRange::default(),
                        OpenDisposition::Persistent,
                        window,
                        cx,
                    );
                }
            })
            .ok()
        })
        .detach();
    }

    /// Lists the folders opened recently in the palette, and opens the one chosen as the
    /// workspace.
    fn on_open_recent(&mut self, _: &OpenRecent, window: &mut Window, cx: &mut Context<Self>) {
        let folders = match self.invoke(ids::WORKSPACE_OPEN_RECENT, CommandArgs::None, window, cx) {
            Some(CommandOutcome::RecentFolders(folders)) => Rc::new(folders),
            _ => return,
        };
        if folders.is_empty() {
            window.push_notification("No folders have been opened yet.", cx);
            return;
        }
        let workspace = cx.weak_entity();
        let palette = self.palette.clone();
        palette.update(cx, |palette, cx| palette.set_query("", window, cx));
        let focus = palette.read(cx).focus_handle(cx);
        window.open_dialog(cx, move |dialog, window, cx| {
            window.focus(&focus, cx);
            let muted = cx.theme().muted_foreground;
            let items: Vec<CommandItem> = folders
                .iter()
                .map(|folder| recent_folder_row(folder, muted))
                .collect();
            let (folders, workspace) = (folders.clone(), workspace.clone());
            dialog.close_button(false).p_0().child(
                Command::new(&palette)
                    .bordered(false)
                    .placeholder("Open a folder opened recently…")
                    .max_h(px(420.))
                    .items(items)
                    .on_confirm(move |index, window, cx| {
                        let Some(folder) = folders.get(index.row).cloned() else {
                            return;
                        };
                        let workspace = workspace.clone();
                        window.close_dialog(cx);
                        window.defer(cx, move |window, cx| {
                            let _ = workspace
                                .update(cx, |this, cx| this.open_folder(folder, window, cx));
                        });
                    }),
            )
        });
    }

    /// Asks for a new page's title and module, the active page's to begin with, and whether to
    /// add it to the module's navigation, then makes it and opens it.
    fn on_new_page(&mut self, _: &NewPage, window: &mut Window, cx: &mut Context<Self>) {
        let modules = Rc::new(self.app.read(cx).engine.new_page_modules());
        if modules.is_empty() {
            window.push_notification("Open a folder holding an Antora component first.", cx);
            return;
        }
        let selected = modules.iter().position(|module| module.active).unwrap_or(0);
        let labels: Vec<String> = modules.iter().map(|module| module.label.clone()).collect();
        let module = cx.new(|cx| {
            SelectState::new(
                labels,
                Some(gpui_component::IndexPath::new(selected)),
                window,
                cx,
            )
        });
        let title = cx.new(|cx| InputState::new(window, cx).placeholder("Title"));
        let add_to_nav = Rc::new(Cell::new(true));
        let first = title.clone();
        let workspace = cx.weak_entity();
        window.open_alert_dialog(cx, move |dialog, _, cx| {
            let (selection, modules) = (module.clone(), modules.clone());
            let chosen = move |cx: &App| {
                selection
                    .read(cx)
                    .selected_index(cx)
                    .and_then(|index| modules.get(index.row))
                    .cloned()
            };
            let has_nav = chosen(cx).is_some_and(|module| module.nav.is_some());
            let (title, add_to_nav, workspace) =
                (title.clone(), add_to_nav.clone(), workspace.clone());
            let toggle = add_to_nav.clone();
            dialog
                .title("New Page")
                .width(px(640.))
                .child(
                    v_flex()
                        .gap_2()
                        .child(Input::new(&title))
                        .child(Select::new(&module))
                        .child(
                            Checkbox::new("new-page-nav")
                                .label("Add to the module\u{2019}s navigation")
                                .checked(has_nav && add_to_nav.get())
                                .disabled(!has_nav)
                                .on_click(move |checked, window, _| {
                                    toggle.set(*checked);
                                    window.refresh();
                                }),
                        ),
                )
                .confirm()
                .ok_text("Create")
                .on_ok(move |_, window, cx| {
                    let Some(module) = chosen(cx) else {
                        return true;
                    };
                    let request = adoc_engine::NewPage {
                        add_to_nav: module.nav.is_some() && add_to_nav.get(),
                        module: module.root,
                        title: title.read(cx).value().to_string(),
                        file: None,
                    };
                    // A refusal keeps the dialog open, to choose another title.
                    workspace
                        .update(cx, |workspace, cx| {
                            workspace
                                .invoke(ids::PAGE_NEW, CommandArgs::NewPage(request), window, cx)
                                .is_some()
                        })
                        .unwrap_or(true)
                })
        });
        first.update(cx, |input, cx| input.focus(window, cx));
    }

    /// New Module: a component version, the module's name (checked as it is typed, the folder
    /// it makes shown), its families, and whether to make a navigation file listed in
    /// `antora.yml` and an index page; Create runs `module.new` and opens the index page.
    fn on_new_module(&mut self, _: &NewModule, window: &mut Window, cx: &mut Context<Self>) {
        let components = Rc::new(self.app.read(cx).engine.new_module_components());
        if components.is_empty() {
            window.push_notification("Open a folder holding an Antora component first.", cx);
            return;
        }
        let selected = components
            .iter()
            .position(|component| component.active)
            .unwrap_or(0);
        let labels: Vec<String> = components
            .iter()
            .map(|component| component.label.clone())
            .collect();
        let component = cx.new(|cx| {
            SelectState::new(
                labels,
                Some(gpui_component::IndexPath::new(selected)),
                window,
                cx,
            )
        });
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("Module name"));
        let title = cx.new(|cx| InputState::new(window, cx).placeholder("Index page title"));
        let families: Rc<Vec<(ResourceFamily, Cell<bool>)>> = Rc::new(
            [
                ResourceFamily::Partial,
                ResourceFamily::Example,
                ResourceFamily::Image,
                ResourceFamily::Attachment,
            ]
            .into_iter()
            .map(|family| {
                let on = adoc_engine::NewModule::DEFAULT_FAMILIES.contains(&family);
                (family, Cell::new(on))
            })
            .collect(),
        );
        let (nav, index) = (Rc::new(Cell::new(true)), Rc::new(Cell::new(true)));
        let first = name.clone();
        let workspace = cx.weak_entity();
        window.open_alert_dialog(cx, move |dialog, _, cx| {
            let (selection, components) = (component.clone(), components.clone());
            let chosen = move |cx: &App| {
                selection
                    .read(cx)
                    .selected_index(cx)
                    .and_then(|index| components.get(index.row))
                    .cloned()
            };
            let typed = name.read(cx).value().trim().to_owned();
            // Checked as it is typed, by the same rule the command applies.
            let checked = chosen(cx).map(|chosen| {
                workspace
                    .upgrade()
                    .map(|workspace| {
                        workspace
                            .read(cx)
                            .app
                            .read(cx)
                            .engine
                            .check_new_module(&chosen.root, &typed)
                            .map_err(|problem| problem.to_string())
                    })
                    .unwrap_or_else(|| Err(String::new()))
            });
            let status = match (&checked, typed.is_empty()) {
                (_, true) => div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child("Lower-case letters, digits, `.`, `_` and `-`."),
                (Some(Ok(folder)), false) => div()
                    .debug_selector(|| "new-module-folder".to_owned())
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(format!("Makes {}", folder.display())),
                (Some(Err(problem)), false) => div()
                    .debug_selector(|| "new-module-problem".to_owned())
                    .text_xs()
                    .text_color(cx.theme().danger)
                    .child(problem.clone()),
                (None, false) => div(),
            };
            let mut boxes = v_flex().gap_1();
            for (number, (family, on)) in families.iter().enumerate() {
                let toggle = families.clone();
                boxes = boxes.child(
                    Checkbox::new(("new-module-family", number))
                        .label(family.directory())
                        .checked(on.get())
                        .on_click(move |checked, window, _| {
                            toggle[number].1.set(*checked);
                            window.refresh();
                        }),
                );
            }
            let (nav_toggle, index_toggle) = (nav.clone(), index.clone());
            let (name, title, families, nav, index, workspace) = (
                name.clone(),
                title.clone(),
                families.clone(),
                nav.clone(),
                index.clone(),
                workspace.clone(),
            );
            dialog
                .title("New Module")
                .width(px(640.))
                .child(
                    v_flex()
                        .gap_2()
                        .child(Select::new(&component))
                        .child(Input::new(&name))
                        .child(status)
                        .child(div().text_xs().child("pages, and:"))
                        .child(boxes)
                        .child(
                            Checkbox::new("new-module-nav")
                                .label("Add a navigation file and list it in antora.yml")
                                .checked(nav_toggle.get())
                                .on_click(move |checked, window, _| {
                                    nav_toggle.set(*checked);
                                    window.refresh();
                                }),
                        )
                        .child(
                            Checkbox::new("new-module-index")
                                .label("Create an index page")
                                .checked(index_toggle.get())
                                .on_click({
                                    let index_toggle = index_toggle.clone();
                                    move |checked, window, _| {
                                        index_toggle.set(*checked);
                                        window.refresh();
                                    }
                                }),
                        )
                        .when(index_toggle.get(), |list| list.child(Input::new(&title))),
                )
                .confirm()
                .ok_text("Create")
                .on_ok(move |_, window, cx| {
                    let Some(component) = chosen(cx) else {
                        return true;
                    };
                    let mut chosen_families = vec![ResourceFamily::Page];
                    chosen_families.extend(
                        families
                            .iter()
                            .filter(|(_, on)| on.get())
                            .map(|(family, _)| *family),
                    );
                    let request = adoc_engine::NewModule {
                        component: component.root,
                        name: name.read(cx).value().trim().to_owned(),
                        families: chosen_families,
                        nav: nav.get(),
                        index_title: index
                            .get()
                            .then(|| title.read(cx).value().trim().to_owned()),
                    };
                    // A refusal keeps the dialog open, to choose another name.
                    workspace
                        .update(cx, |workspace, cx| {
                            workspace
                                .invoke(
                                    ids::MODULE_NEW,
                                    CommandArgs::NewModule(request),
                                    window,
                                    cx,
                                )
                                .is_some()
                        })
                        .unwrap_or(true)
                })
        });
        first.update(cx, |input, cx| input.focus(window, cx));
    }

    /// Lists the workspace's files in the palette, ranked by the engine as the query changes,
    /// and opens the one chosen as an ordinary tab.
    fn on_quick_open(&mut self, _: &QuickOpen, window: &mut Window, cx: &mut Context<Self>) {
        let matches = Rc::new(std::cell::RefCell::new(
            self.quick_open_matches("", window, cx),
        ));
        let workspace = cx.weak_entity();
        let palette = self.palette.clone();
        palette.update(cx, |palette, cx| palette.set_query("", window, cx));
        let focus = palette.read(cx).focus_handle(cx);
        window.open_dialog(cx, move |dialog, window, cx| {
            window.focus(&focus, cx);
            let muted = cx.theme().muted_foreground;
            let items: Vec<CommandItem> = matches
                .borrow()
                .iter()
                .map(|item| quick_open_row(item, muted))
                .collect();
            dialog.close_button(false).p_0().child(
                Command::new(&palette)
                    .bordered(false)
                    // The engine ranks the files; the palette shows them as given.
                    .filterable(false)
                    .placeholder("Open a file by name, title or resource id…")
                    .max_h(px(420.))
                    .items(items)
                    .on_query({
                        let workspace = workspace.clone();
                        let matches = matches.clone();
                        move |query, window, cx| {
                            if let Ok(found) = workspace
                                .update(cx, |this, cx| this.quick_open_matches(query, window, cx))
                            {
                                *matches.borrow_mut() = found;
                                window.refresh();
                            }
                        }
                    })
                    .on_confirm({
                        let workspace = workspace.clone();
                        let matches = matches.clone();
                        move |index, window, cx| {
                            let Some(path) = matches
                                .borrow()
                                .get(index.row)
                                .map(|item| item.path.clone())
                            else {
                                return;
                            };
                            let workspace = workspace.clone();
                            window.close_dialog(cx);
                            window.defer(cx, move |window, cx| {
                                let _ = workspace.update(cx, |this, cx| {
                                    this.open_at(
                                        &path,
                                        SourceRange::default(),
                                        OpenDisposition::Persistent,
                                        window,
                                        cx,
                                    )
                                });
                            });
                        }
                    }),
            )
        });
    }

    /// The engine's Quick Open matches for `query`.
    fn quick_open_matches(
        &mut self,
        query: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<adoc_engine::QuickOpenItem> {
        match self.invoke(
            ids::WORKSPACE_QUICK_OPEN,
            CommandArgs::Query {
                query: query.to_owned(),
                document: None,
            },
            window,
            cx,
        ) {
            Some(CommandOutcome::QuickOpen(items)) => items,
            _ => Vec::new(),
        }
    }

    fn on_save(&mut self, _: &Save, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.active_document(cx) {
            self.invoke(ids::DOCUMENT_SAVE, CommandArgs::Document(id), window, cx);
        }
    }

    fn on_save_all(&mut self, _: &SaveAll, window: &mut Window, cx: &mut Context<Self>) {
        self.invoke(ids::DOCUMENT_SAVE_ALL, CommandArgs::None, window, cx);
    }

    fn on_reload(&mut self, _: &Reload, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.active_document(cx) {
            self.invoke(ids::DOCUMENT_RELOAD, CommandArgs::Document(id), window, cx);
        }
    }

    fn on_overwrite(&mut self, _: &Overwrite, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.active_document(cx) {
            self.invoke(
                ids::DOCUMENT_OVERWRITE,
                CommandArgs::Document(id),
                window,
                cx,
            );
        }
    }

    /// Whether the window may close now. With pages unsaved it asks first, and closes once
    /// answered: Save saves them, Don't Save closes them without saving (so recovery offers
    /// nothing back), Cancel keeps the window.
    fn window_should_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.may_leave(Leaving::Window, window, cx)
    }

    /// File › Quit: quits now with nothing unsaved; otherwise asks as closing the window does,
    /// and quits once answered. A quit the system asks for (logging out, the Dock) does not
    /// come here: it keeps unsaved text for Recover Unsaved Changes.
    pub(crate) fn quit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.may_leave(Leaving::App, window, cx) {
            crate::app::quit_now(&self.app, cx);
        }
    }

    /// Whether the window may close, or the app quit, now; with pages unsaved, asks first.
    fn may_leave(&mut self, leaving: Leaving, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.closing {
            return true;
        }
        let engine = &self.app.read(cx).engine;
        let unsaved: Vec<DocumentId> = engine
            .documents()
            .filter(|document| document.dirty)
            .map(|document| document.id)
            .collect();
        if unsaved.is_empty() {
            self.write_session(cx);
            return true;
        }
        let untitled = unsaved.iter().any(|id| {
            engine
                .document(*id)
                .is_some_and(|document| document.untitled)
        });
        let names: Vec<String> = unsaved
            .iter()
            .map(|id| self.document_name(*id, cx))
            .collect();
        let mut message = match &names[..] {
            [name] => format!("{name} has unsaved changes."),
            [rest @ .., last] => format!("{} and {last} have unsaved changes.", rest.join(", ")),
            [] => unreachable!(),
        };
        if untitled {
            message.push_str(
                " Save keeps untitled pages for Recover Unsaved Changes the next time you open \
                 AdocFoundry.",
            );
        }
        let workspace = cx.entity().downgrade();
        window.open_dialog(cx, move |dialog, _, _| {
            let choice = |selector: &'static str, label: &'static str, answer: CloseAnswer| {
                let workspace = workspace.clone();
                Button::new(selector)
                    .label(label)
                    .debug_selector(move || selector.to_owned())
                    .on_click(move |_, window, cx| {
                        window.close_dialog(cx);
                        if let Some(workspace) = workspace.upgrade() {
                            workspace.update(cx, |workspace, cx| {
                                workspace.close_window(answer, leaving, window, cx);
                            });
                        }
                    })
            };
            let title = match leaving {
                Leaving::Window => "Save changes before closing?",
                Leaving::App => "Save changes before quitting?",
            };
            dialog.title(title).child(
                v_flex().gap_3().child(message.clone()).child(
                    h_flex()
                        .gap_2()
                        .justify_end()
                        .child(choice("close-window-cancel", "Cancel", CloseAnswer::Cancel))
                        .child(
                            choice("close-window-discard", "Don't Save", CloseAnswer::Discard)
                                .danger(),
                        )
                        .child(choice("close-window-save", "Save", CloseAnswer::Save).primary()),
                ),
            )
        });
        false
    }

    /// Closes the window, or quits, as `answer` says, once asked about unsaved pages. A quit
    /// that does not happen discards any update waiting for it.
    fn close_window(
        &mut self,
        answer: CloseAnswer,
        leaving: Leaving,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let staying = |this: &Self, window: &mut Window, cx: &mut Context<Self>| {
            if leaving == Leaving::App {
                crate::updates::discard_staged(&this.app, window, cx);
            }
        };
        match answer {
            CloseAnswer::Cancel => return staying(self, window, cx),
            // A page that changed on disk shows its own dialog, and the window stays.
            CloseAnswer::Save => {
                if self
                    .invoke(ids::DOCUMENT_SAVE_ALL, CommandArgs::None, window, cx)
                    .is_none()
                {
                    return staying(self, window, cx);
                }
                self.write_session(cx);
            }
            CloseAnswer::Discard => {
                // The session keeps the tabs; closing every page without saving, pinned ones
                // too, drops their recovery records.
                self.write_session(cx);
                self.app.update(cx, |app, cx| {
                    let _ = app.invoke(ids::DOCUMENT_CLOSE_ALL, CommandArgs::None, cx);
                    let left: Vec<DocumentId> =
                        app.engine.documents().map(|document| document.id).collect();
                    for id in left {
                        let _ = app.invoke(ids::DOCUMENT_CLOSE, CommandArgs::Document(id), cx);
                    }
                });
            }
        }
        self.closing = true;
        match leaving {
            Leaving::Window => window.remove_window(),
            Leaving::App => crate::app::quit_now(&self.app, cx),
        }
    }

    /// Runs `command` (Close, or Close Others, Left, Right, Clean or All) on the tab of `item`,
    /// first asking once whether to discard the unsaved changes of any tab it would close.
    fn close_tabs(
        &mut self,
        command: adoc_engine::CommandId,
        item: TabItem,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let engine = &self.app.read(cx).engine;
        let names: Vec<String> = engine
            .closed_by(command, item)
            .into_iter()
            .filter_map(TabItem::document)
            .filter(|closed| {
                engine
                    .document(*closed)
                    .is_some_and(|document| document.dirty)
            })
            .map(|closed| self.document_name(closed, cx))
            .collect();
        if names.is_empty() {
            self.invoke(command, item_args(item), window, cx);
            return;
        }
        let app = self.app.clone();
        let message = match &names[..] {
            [name] => format!("{name} has unsaved changes."),
            [rest @ .., last] => format!("{} and {last} have unsaved changes.", rest.join(", ")),
            [] => unreachable!(),
        };
        window.open_alert_dialog(cx, move |dialog, _, _| {
            let app = app.clone();
            dialog
                .title("Discard unsaved changes?")
                .child(message.clone())
                .confirm()
                .ok_text("Discard")
                .on_ok(move |_, _, cx| {
                    app.update(cx, |app, cx| {
                        let _ = app.invoke(command, item_args(item), cx);
                    });
                    true
                })
        });
    }

    fn close_active(
        &mut self,
        command: adoc_engine::CommandId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(item) = self.active_item(cx) {
            self.close_tabs(command, item, window, cx);
        }
    }

    fn on_close(&mut self, _: &CloseDocument, window: &mut Window, cx: &mut Context<Self>) {
        self.close_active(ids::DOCUMENT_CLOSE, window, cx);
    }

    fn on_close_others(&mut self, _: &CloseOthers, window: &mut Window, cx: &mut Context<Self>) {
        self.close_active(ids::DOCUMENT_CLOSE_OTHERS, window, cx);
    }

    fn on_close_left(&mut self, _: &CloseLeft, window: &mut Window, cx: &mut Context<Self>) {
        self.close_active(ids::DOCUMENT_CLOSE_LEFT, window, cx);
    }

    fn on_close_right(&mut self, _: &CloseRight, window: &mut Window, cx: &mut Context<Self>) {
        self.close_active(ids::DOCUMENT_CLOSE_RIGHT, window, cx);
    }

    fn on_close_clean(&mut self, _: &CloseClean, window: &mut Window, cx: &mut Context<Self>) {
        self.close_active(ids::DOCUMENT_CLOSE_CLEAN, window, cx);
    }

    fn on_close_all(&mut self, _: &CloseAll, window: &mut Window, cx: &mut Context<Self>) {
        self.close_active(ids::DOCUMENT_CLOSE_ALL, window, cx);
    }

    fn on_undo(&mut self, _: &Undo, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(editor) = self.active_editor().cloned() {
            editor.update(cx, |editor, cx| editor.undo(false, cx));
        }
    }

    /// Runs a mark or insert command on the source editor's selection. The visual editor
    /// handles the same actions itself while it has focus, so this is reached from the source
    /// editor or the palette.
    fn source_selection_command(
        &mut self,
        command: adoc_engine::CommandId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(editor) = self.active_editor().cloned() else {
            return;
        };
        let document = editor.read(cx).document();
        if self.app.read(cx).engine.editor_mode(document) == EditorMode::Visual {
            return;
        }
        editor.update(cx, |editor, cx| {
            editor.run_on_selection(command, window, cx)
        });
    }

    fn on_toggle_strong(&mut self, _: &ToggleStrong, window: &mut Window, cx: &mut Context<Self>) {
        self.source_selection_command(ids::EDIT_TOGGLE_STRONG, window, cx);
    }

    fn on_toggle_emphasis(
        &mut self,
        _: &ToggleEmphasis,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.source_selection_command(ids::EDIT_TOGGLE_EMPHASIS, window, cx);
    }

    fn on_toggle_code(&mut self, _: &ToggleCode, window: &mut Window, cx: &mut Context<Self>) {
        self.source_selection_command(ids::EDIT_TOGGLE_CODE, window, cx);
    }

    fn on_toggle_highlight(
        &mut self,
        _: &ToggleHighlight,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.source_selection_command(ids::EDIT_TOGGLE_HIGHLIGHT, window, cx);
    }

    fn on_insert_table(&mut self, _: &InsertTable, window: &mut Window, cx: &mut Context<Self>) {
        self.source_selection_command(ids::EDIT_INSERT_TABLE, window, cx);
    }

    fn on_insert_code_block(
        &mut self,
        _: &InsertCodeBlock,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.source_selection_command(ids::EDIT_INSERT_CODE_BLOCK, window, cx);
    }

    fn on_insert_admonition(
        &mut self,
        _: &InsertAdmonition,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.source_selection_command(ids::EDIT_INSERT_ADMONITION, window, cx);
    }

    fn on_insert_link(&mut self, _: &InsertLink, window: &mut Window, cx: &mut Context<Self>) {
        self.source_selection_command(ids::EDIT_INSERT_LINK, window, cx);
    }

    fn on_insert_image(&mut self, _: &InsertImage, window: &mut Window, cx: &mut Context<Self>) {
        self.source_selection_command(ids::EDIT_INSERT_IMAGE, window, cx);
    }

    fn on_redo(&mut self, _: &Redo, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(editor) = self.active_editor().cloned() {
            editor.update(cx, |editor, cx| editor.undo(true, cx));
        }
    }

    fn on_follow_link(&mut self, _: &FollowLink, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((id, offset)) = self.caret(window, cx) {
            follow_link(self.app.clone(), id, offset, window, cx);
        }
    }

    fn on_go_to_definition(
        &mut self,
        _: &GoToDefinition,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.on_follow_link(&FollowLink, window, cx);
    }

    /// Lists the references to the anchor at the caret, or else to the page, in the panel
    /// below the editor.
    fn on_find_references(
        &mut self,
        _: &FindReferences,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((id, offset)) = self.caret(window, cx) else {
            return;
        };
        if let Some(CommandOutcome::References(found)) = self.invoke(
            ids::NAVIGATE_FIND_REFERENCES,
            CommandArgs::Offset { id, offset },
            window,
            cx,
        ) {
            let found = found.clone();
            self.references
                .update(cx, |references, cx| references.show(found, cx));
            self.show_references = true;
            self.show_attribute = false;
            self.show_search = false;
            cx.notify();
        }
    }

    /// Shows where the value of the attribute at the caret comes from, in the panel below the
    /// editor.
    fn on_inspect_attribute(
        &mut self,
        _: &InspectAttribute,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((id, offset)) = self.caret(window, cx) else {
            return;
        };
        if let Some(CommandOutcome::Attribute(found)) = self.invoke(
            ids::NAVIGATE_INSPECT_ATTRIBUTE,
            CommandArgs::Offset { id, offset },
            window,
            cx,
        ) {
            let found = found.clone().map(|found| *found);
            self.attribute
                .update(cx, |attribute, cx| attribute.show(found, cx));
            self.show_attribute = true;
            self.show_references = false;
            self.show_search = false;
            cx.notify();
        }
    }

    /// The Inspect Attribute panel's rows, as shown.
    #[cfg(test)]
    pub fn attribute_for_test(&self, cx: &App) -> Vec<String> {
        if !self.show_attribute {
            return Vec::new();
        }
        self.attribute.read(cx).rows_for_test()
    }

    /// The Find References panel's rows, as shown.
    #[cfg(test)]
    pub fn references_for_test(&self, cx: &App) -> Vec<String> {
        if !self.show_references {
            return Vec::new();
        }
        self.references.read(cx).rows_for_test(cx)
    }

    fn on_go_back(&mut self, _: &GoBack, window: &mut Window, cx: &mut Context<Self>) {
        self.invoke(ids::NAVIGATE_BACK, CommandArgs::None, window, cx);
    }

    fn on_go_forward(&mut self, _: &GoForward, window: &mut Window, cx: &mut Context<Self>) {
        self.invoke(ids::NAVIGATE_FORWARD, CommandArgs::None, window, cx);
    }

    fn on_peek_include(&mut self, _: &PeekInclude, window: &mut Window, cx: &mut Context<Self>) {
        let Some((id, offset)) = self.caret(window, cx) else {
            return;
        };
        let Some(CommandOutcome::Peek { location, text }) = self.invoke(
            ids::NAVIGATE_PEEK_INCLUDE,
            CommandArgs::Offset { id, offset },
            window,
            cx,
        ) else {
            return;
        };
        let peek = cx.new(|cx| {
            let mut state = EditorState::new(window, cx)
                .language(language::ASCIIDOC)
                .line_number(true)
                .default_value(text);
            state.set_readonly(true, cx);
            state
        });
        let roots = self.app.read(cx).engine.roots().to_vec();
        let title: SharedString = sidebar::display_path(&location.path, &roots).into();
        let path = location.path.clone();
        let workspace = cx.weak_entity();
        window.open_alert_dialog(cx, move |dialog, _, _| {
            let path = path.clone();
            let workspace = workspace.clone();
            dialog
                .title(title.clone())
                .width(px(760.))
                .child(div().h(px(420.)).child(Editor::new(&peek).h(px(420.))))
                .confirm()
                .ok_text("Open")
                .on_ok(move |_, window, cx| {
                    if let Some(workspace) = workspace.upgrade() {
                        workspace.update(cx, |workspace, cx| {
                            workspace.open_at(
                                &path,
                                SourceRange::default(),
                                OpenDisposition::Preview,
                                window,
                                cx,
                            );
                        });
                    }
                    true
                })
        });
    }

    fn on_find(&mut self, _: &FindInWorkspace, window: &mut Window, cx: &mut Context<Self>) {
        self.show_search = true;
        self.show_references = false;
        self.show_attribute = false;
        self.search
            .update(cx, |search, cx| search.focus(window, cx));
        cx.notify();
    }

    fn on_replace(&mut self, _: &ReplaceInWorkspace, window: &mut Window, cx: &mut Context<Self>) {
        self.on_find(&FindInWorkspace, window, cx);
    }

    /// F2: renames the anchor at the caret when there is one, else the page.
    fn on_rename(&mut self, _: &RenamePage, window: &mut Window, cx: &mut Context<Self>) {
        let anchor = self.caret(window, cx).and_then(|(id, offset)| {
            let current = self.app.read(cx).engine.anchor_at(id, offset)?;
            Some((id, offset, current))
        });
        if let Some((id, offset, current)) = anchor {
            self.rename_anchor(id, offset, current, window, cx);
            return;
        }
        self.rename_page(window, cx);
    }

    fn on_rename_anchor(&mut self, _: &RenameAnchor, window: &mut Window, cx: &mut Context<Self>) {
        let Some((id, offset)) = self.caret(window, cx) else {
            return;
        };
        match self.app.read(cx).engine.anchor_at(id, offset) {
            Some(current) => self.rename_anchor(id, offset, current, window, cx),
            None => window.push_notification(
                "Put the caret on an anchor, a section heading or a reference to one.",
                cx,
            ),
        }
    }

    /// Asks for the anchor's new id, then previews renaming it and every reference to it.
    fn rename_anchor(
        &mut self,
        id: DocumentId,
        offset: usize,
        current: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let input = cx.new(|cx| InputState::new(window, cx).default_value(current));
        let first = input.clone();
        let workspace = cx.weak_entity();
        window.open_alert_dialog(cx, move |dialog, _, _| {
            let input = input.clone();
            let workspace = workspace.clone();
            dialog
                .title("Rename Anchor")
                .width(px(640.))
                .child(
                    v_flex()
                        .gap_2()
                        .child("New id; every reference to it is rewritten.")
                        .child(Input::new(&input)),
                )
                .confirm()
                .ok_text("Preview")
                .on_ok(move |_, window, cx| {
                    let new_id = input.read(cx).value().to_string();
                    let Some(workspace) = workspace.upgrade() else {
                        return true;
                    };
                    workspace.update(cx, |workspace, cx| {
                        if let Some(CommandOutcome::Preview(preview)) = workspace.invoke(
                            ids::ANCHOR_RENAME,
                            CommandArgs::Text {
                                id,
                                range: SourceRange::new(offset, offset),
                                text: new_id,
                            },
                            window,
                            cx,
                        ) {
                            let preview = preview.clone();
                            let handle = cx.weak_entity();
                            window.defer(cx, move |window, cx| {
                                if let Some(workspace) = handle.upgrade() {
                                    workspace.update(cx, |workspace, cx| {
                                        workspace.show_preview(preview, window, cx);
                                    });
                                }
                            });
                        }
                    });
                    true
                })
        });
        first.update(cx, |input, cx| input.focus(window, cx));
    }

    fn rename_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.active_document(cx) {
            self.rename_document(id, window, cx);
        }
    }

    /// Asks for page `id`'s new path, then previews renaming it and rewriting every xref to it.
    fn rename_document(&mut self, id: DocumentId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self
            .app
            .read(cx)
            .engine
            .document(id)
            .map(|document| document.path.clone())
        else {
            return;
        };
        let input =
            cx.new(|cx| InputState::new(window, cx).default_value(path.display().to_string()));
        let workspace = cx.weak_entity();
        window.open_alert_dialog(cx, move |dialog, _, _| {
            let input = input.clone();
            let workspace = workspace.clone();
            dialog
                .title("Rename Page")
                .width(px(640.))
                .child(
                    v_flex()
                        .gap_2()
                        .child("New path; every xref to the page is rewritten.")
                        .child(Input::new(&input)),
                )
                .confirm()
                .ok_text("Preview")
                .on_ok(move |_, window, cx| {
                    let new_path = std::path::PathBuf::from(input.read(cx).value().to_string());
                    let Some(workspace) = workspace.upgrade() else {
                        return true;
                    };
                    workspace.update(cx, |workspace, cx| {
                        if let Some(CommandOutcome::Preview(preview)) = workspace.invoke(
                            ids::PAGE_RENAME,
                            CommandArgs::Rename { id, new_path },
                            window,
                            cx,
                        ) {
                            let preview = preview.clone();
                            let handle = cx.weak_entity();
                            window.defer(cx, move |window, cx| {
                                if let Some(workspace) = handle.upgrade() {
                                    workspace.update(cx, |workspace, cx| {
                                        workspace.show_preview(preview, window, cx);
                                    });
                                }
                            });
                        }
                    });
                    true
                })
        });
    }

    fn on_reindex(&mut self, _: &Reindex, window: &mut Window, cx: &mut Context<Self>) {
        self.invoke(ids::WORKSPACE_REINDEX, CommandArgs::None, window, cx);
    }

    fn on_refresh_git(&mut self, _: &RefreshGit, window: &mut Window, cx: &mut Context<Self>) {
        self.invoke(ids::GIT_REFRESH, CommandArgs::None, window, cx);
    }

    /// The active document and the caret the user is working with, for commands that act at
    /// the caret: the visual editor's in Visual mode, or in Split mode while it has focus,
    /// otherwise the source editor's.
    fn caret(&self, window: &Window, cx: &App) -> Option<(DocumentId, usize)> {
        let editor = self.active_editor()?.read(cx);
        let id = editor.document();
        let offset = match self.caret_visual(id, window, cx) {
            // Read-only text is selected, and no caret shows.
            Some(visual) if visual.read(cx).reading().is_some() => return None,
            Some(visual) => visual.read(cx).selection().head,
            None => editor.cursor(cx),
        };
        Some((id, offset))
    }

    fn on_revert_change(&mut self, _: &RevertChange, window: &mut Window, cx: &mut Context<Self>) {
        let Some((id, offset)) = self.caret(window, cx) else {
            return;
        };
        self.invoke(
            ids::GIT_REVERT_HUNK,
            CommandArgs::Offset { id, offset },
            window,
            cx,
        );
    }

    /// Comments out, or back in, the lines the source editor's selection touches.
    fn on_toggle_line_comment(
        &mut self,
        _: &ToggleLineComment,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.source_selection_command(ids::EDIT_TOGGLE_LINE_COMMENT, window, cx);
    }

    fn on_format_table(&mut self, _: &FormatTable, window: &mut Window, cx: &mut Context<Self>) {
        let Some((id, offset)) = self.caret(window, cx) else {
            return;
        };
        self.invoke(
            ids::EDIT_FORMAT_TABLE,
            CommandArgs::Offset { id, offset },
            window,
            cx,
        );
    }

    fn on_next_change(&mut self, _: &NextChange, window: &mut Window, cx: &mut Context<Self>) {
        self.go_to_change(ids::GIT_NEXT_CHANGE, window, cx);
    }

    fn on_previous_change(
        &mut self,
        _: &PreviousChange,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.go_to_change(ids::GIT_PREVIOUS_CHANGE, window, cx);
    }

    fn go_to_change(
        &mut self,
        command: adoc_engine::CommandId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((id, offset)) = self.caret(window, cx) else {
            return;
        };
        if let Some(CommandOutcome::Location(location)) =
            self.invoke(command, CommandArgs::Offset { id, offset }, window, cx)
        {
            self.open_at(
                &location.path,
                location.range,
                OpenDisposition::Persistent,
                window,
                cx,
            );
        }
    }

    fn on_toggle_blame(&mut self, _: &ToggleBlame, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(editor) = self.active_editor().cloned() {
            editor.update(cx, |editor, cx| editor.toggle_blame(window, cx));
        }
    }

    fn on_open_on_remote(&mut self, _: &OpenOnRemote, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(url) = self.remote_link(ids::NAVIGATE_OPEN_ON_REMOTE, window, cx) {
            open_address(&url, window, cx);
        }
    }

    fn on_copy_remote_link(
        &mut self,
        _: &CopyRemoteLink,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(url) = self.remote_link(ids::NAVIGATE_COPY_REMOTE_LINK, window, cx) {
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(url.clone()));
            window.push_notification(format!("Copied {url}"), cx);
        }
    }

    /// The address of the caret's line on the hosting site, from `command`.
    fn remote_link(
        &mut self,
        command: adoc_engine::CommandId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<String> {
        let (id, offset) = self.caret(window, cx)?;
        match self.invoke(command, CommandArgs::Offset { id, offset }, window, cx)? {
            CommandOutcome::Url(url) => Some(url),
            _ => None,
        }
    }

    /// The active document's path, for commands that act on the file.
    fn active_path(&self, cx: &App) -> Option<std::path::PathBuf> {
        let engine = &self.app.read(cx).engine;
        engine
            .active()
            .and_then(|id| engine.document(id))
            .map(|document| document.path.clone())
    }

    fn on_stage_file(&mut self, _: &StageFile, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(path) = self.active_path(cx) {
            self.invoke(ids::GIT_STAGE, CommandArgs::Path(path), window, cx);
        }
    }

    fn on_unstage_file(&mut self, _: &UnstageFile, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(path) = self.active_path(cx) {
            self.invoke(ids::GIT_UNSTAGE, CommandArgs::Path(path), window, cx);
        }
    }

    fn on_stage_all(&mut self, _: &StageAll, window: &mut Window, cx: &mut Context<Self>) {
        self.invoke(ids::GIT_STAGE_ALL_ADOC, CommandArgs::None, window, cx);
    }

    fn on_commit_changes(
        &mut self,
        _: &CommitChanges,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_commit_dialog(String::new(), Vec::new(), window, cx);
    }

    /// Asks where to write the active page's PDF, then exports it on the engine's workers.
    fn on_export_page_pdf(
        &mut self,
        _: &ExportPagePdf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.export_page(
            ids::EXPORT_PDF_PAGE,
            "pdf",
            |target, output| pdf_export(target, None, output),
            window,
            cx,
        );
    }

    /// Asks where to write the active page as HTML, then exports it on the engine's workers.
    fn on_export_page_html(
        &mut self,
        _: &ExportPageHtml,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.export_page(
            ids::EXPORT_HTML_PAGE,
            "html",
            |target, output| pdf_export(target, None, output),
            window,
            cx,
        );
    }

    /// Asks where to write the active page as a Word document, then exports it.
    fn on_export_page_docx(
        &mut self,
        _: &ExportPageDocx,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.export_page(ids::EXPORT_DOCX_PAGE, "docx", docx_export, window, cx);
    }

    /// Offers the looks a Word export can have, then asks where to write the active page in
    /// the one chosen.
    fn on_export_page_docx_themed(
        &mut self,
        _: &ExportPageDocxThemed,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let engine = &self.app.read(cx).engine;
        if engine.active().is_none() {
            window.push_notification("Open a page to export it.", cx);
            return;
        }
        let looks = engine.docx_looks();
        let labels = looks.iter().map(look_label).collect();
        self.pick(
            "Choose a look for the Word document…",
            labels,
            window,
            cx,
            move |this, index, window, cx| {
                let look = looks[index].choice.clone();
                this.export_page(
                    ids::EXPORT_DOCX_PAGE_THEMED,
                    "docx",
                    move |target, output| docx_export_in(target, output, Some(look)),
                    window,
                    cx,
                );
            },
        );
    }

    /// Offers the looks a Word export can have, then asks where to write the component's book
    /// in the one chosen.
    fn on_export_component_docx_themed(
        &mut self,
        _: &ExportComponentDocxThemed,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let looks = self.app.read(cx).engine.docx_looks();
        let labels = looks.iter().map(look_label).collect();
        self.pick(
            "Choose a look for the Word book…",
            labels,
            window,
            cx,
            move |this, index, window, cx| {
                let look = looks[index].choice.clone();
                this.export_component(
                    ids::EXPORT_DOCX_COMPONENT_THEMED,
                    "docx",
                    move |target, output| docx_export_in(target, output, Some(look)),
                    window,
                    cx,
                );
            },
        );
    }

    /// Asks where to write the active page, suggesting its name with `extension` beside it,
    /// then runs `command` with the arguments `args` makes of the page and the path chosen.
    fn export_page(
        &mut self,
        command: adoc_engine::CommandId,
        extension: &str,
        args: impl FnOnce(ExportTarget, PathBuf) -> CommandArgs + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let engine = &self.app.read(cx).engine;
        let Some(id) = engine.active() else {
            window.push_notification("Open a page to export it.", cx);
            return;
        };
        let Some(path) = engine.document(id).map(|document| document.path.clone()) else {
            return;
        };
        if self.protection_refused(&ExportTarget::Page(id), extension, window, cx) {
            return;
        }
        let directory = path.parent().map(Path::to_path_buf).unwrap_or_default();
        let name = path
            .file_stem()
            .map(|stem| format!("{}.{extension}", stem.to_string_lossy()));
        self.export_to(
            command,
            move |output| args(ExportTarget::Page(id), output),
            &directory,
            name,
            window,
            cx,
        );
    }

    /// Offers the bundled and workspace themes, then asks where to write the active page's PDF
    /// in the one chosen.
    fn on_export_page_pdf_with_theme(
        &mut self,
        _: &ExportPagePdfWithTheme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let engine = &self.app.read(cx).engine;
        if engine.active().is_none() {
            window.push_notification("Open a page to export it.", cx);
            return;
        }
        let themes = engine.pdf_themes();
        let labels = themes
            .iter()
            .map(|theme| match &theme.file {
                Some(file) => format!("{} — {}", theme.name, file.display()),
                None => format!("{} (bundled)", theme.name),
            })
            .collect();
        self.pick(
            "Choose a PDF theme…",
            labels,
            window,
            cx,
            move |this, index, window, cx| {
                let theme = themes[index].name.clone();
                this.export_page(
                    ids::EXPORT_PDF_PAGE,
                    "pdf",
                    move |target, output| pdf_export(target, Some(theme), output),
                    window,
                    cx,
                );
            },
        );
    }

    /// Offers the workspace's publication profiles, then exports the one chosen to its output.
    fn on_export_pdf_profile(
        &mut self,
        _: &ExportPdfProfile,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let settings = self.app.read(cx).engine.settings();
        let profiles = settings
            .pdf
            .profiles
            .iter()
            .map(|profile| profile.name.clone());
        let profiles: Vec<String> = profiles.collect();
        self.export_profile(
            ids::EXPORT_PDF_PROFILE,
            profiles,
            "No PDF profiles: add a [pdf.profiles.<name>] table to the workspace's .adocfoundry.toml.",
            "Export a PDF profile…",
            window,
            cx,
        );
    }

    /// Offers the Kindle formats, then asks where to write the active page in the one chosen.
    /// No preview is opened: a Kindle book is read on a Kindle.
    fn on_export_page_kindle(
        &mut self,
        _: &ExportPageKindle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let engine = &self.app.read(cx).engine;
        if engine.active().is_none() {
            window.push_notification("Open a page to export it.", cx);
            return;
        }
        let formats = kindle_formats(engine.settings().kindle.format);
        let labels = formats.iter().map(|(_, label)| label.clone()).collect();
        self.pick(
            "Choose a Kindle format…",
            labels,
            window,
            cx,
            move |this, index, window, cx| {
                let format = formats[index].0;
                this.export_page(
                    ids::EXPORT_KINDLE_PAGE,
                    format.extension(),
                    move |target, output| kindle_export(target, format, output),
                    window,
                    cx,
                );
            },
        );
    }

    /// Offers the Kindle formats, then asks where to write the component's book in the one
    /// chosen.
    fn on_export_component_kindle(
        &mut self,
        _: &ExportComponentKindle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let formats = kindle_formats(self.app.read(cx).engine.settings().kindle.format);
        let labels = formats.iter().map(|(_, label)| label.clone()).collect();
        self.pick(
            "Choose a Kindle format…",
            labels,
            window,
            cx,
            move |this, index, window, cx| {
                let format = formats[index].0;
                this.export_component(
                    ids::EXPORT_KINDLE_COMPONENT,
                    format.extension(),
                    move |target, output| kindle_export(target, format, output),
                    window,
                    cx,
                );
            },
        );
    }

    /// Offers the workspace's Kindle publication profiles, then exports the one chosen.
    fn on_export_kindle_profile(
        &mut self,
        _: &ExportKindleProfile,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let profiles = self.app.read(cx).engine.kindle_profiles();
        self.export_profile(
            ids::EXPORT_KINDLE_PROFILE,
            profiles,
            "No Kindle profiles: add a [kindle.profiles.<name>] table to the workspace's .adocfoundry.toml.",
            "Export a Kindle profile…",
            window,
            cx,
        );
    }

    /// Asks where to write the active page as an EPUB book, then exports it. No preview is
    /// opened and no reader launched: an EPUB book is read in a reading application.
    fn on_export_page_epub(
        &mut self,
        _: &ExportPageEpub,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.export_page(ids::EXPORT_EPUB_PAGE, "epub", epub_export, window, cx);
    }

    /// Asks where to write the active page's component as an EPUB book, then exports it.
    fn on_export_component_epub(
        &mut self,
        _: &ExportComponentEpub,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.export_component(ids::EXPORT_EPUB_COMPONENT, "epub", epub_export, window, cx);
    }

    /// Offers the workspace's EPUB publication profiles, then exports the one chosen.
    fn on_export_epub_profile(
        &mut self,
        _: &ExportEpubProfile,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let profiles = self.app.read(cx).engine.epub_profiles();
        self.export_profile(
            ids::EXPORT_EPUB_PROFILE,
            profiles,
            "No EPUB profiles: add an [epub.profiles.<name>] table to the workspace's .adocfoundry.toml.",
            "Export an EPUB profile…",
            window,
            cx,
        );
    }

    /// Asks where to write the active page as a DocBook article, then exports it, its pictures
    /// in the folder beside it. Nothing is opened: DocBook is for a DocBook toolchain.
    fn on_export_page_docbook(
        &mut self,
        _: &ExportPageDocBook,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.export_page(ids::EXPORT_DOCBOOK_PAGE, "xml", docbook_export, window, cx);
    }

    /// Asks where to write the active page's component as a DocBook book, then exports it.
    fn on_export_component_docbook(
        &mut self,
        _: &ExportComponentDocBook,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.export_component(
            ids::EXPORT_DOCBOOK_COMPONENT,
            "xml",
            docbook_export,
            window,
            cx,
        );
    }

    /// Offers the workspace's DocBook publication profiles, then exports the one chosen.
    fn on_export_docbook_profile(
        &mut self,
        _: &ExportDocBookProfile,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let profiles = self.app.read(cx).engine.docbook_profiles();
        self.export_profile(
            ids::EXPORT_DOCBOOK_PROFILE,
            profiles,
            "No DocBook profiles: add a [docbook.profiles.<name>] table to the workspace's .adocfoundry.toml.",
            "Export a DocBook profile…",
            window,
            cx,
        );
    }

    /// Offers the workspace's Word publication profiles, then exports the one chosen.
    fn on_export_docx_profile(
        &mut self,
        _: &ExportDocxProfile,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let settings = self.app.read(cx).engine.settings();
        let profiles = settings
            .docx
            .profiles
            .iter()
            .map(|profile| profile.name.clone());
        let profiles: Vec<String> = profiles.collect();
        self.export_profile(
            ids::EXPORT_DOCX_PROFILE,
            profiles,
            "No DOCX profiles: add a [docx.profiles.<name>] table to the workspace's .adocfoundry.toml.",
            "Export a DOCX profile…",
            window,
            cx,
        );
    }

    /// Offers `profiles`, or says `none` when there are none, and runs `command` on the one
    /// chosen.
    fn export_profile(
        &mut self,
        command: adoc_engine::CommandId,
        profiles: Vec<String>,
        none: &'static str,
        placeholder: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if profiles.is_empty() {
            window.push_notification(none, cx);
            return;
        }
        self.pick(
            placeholder,
            profiles.clone(),
            window,
            cx,
            move |this, index, window, cx| {
                this.invoke(
                    command,
                    CommandArgs::Profile(profiles[index].clone()),
                    window,
                    cx,
                );
                cx.notify();
            },
        );
    }

    /// Shows `labels` in the palette's list and calls `chosen` with the index picked, once the
    /// list has closed and handed focus back.
    fn pick(
        &mut self,
        placeholder: &'static str,
        labels: Vec<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
        chosen: impl Fn(&mut Self, usize, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let items: Vec<CommandItem> = labels
            .into_iter()
            .map(|label| CommandItem::new().label(label))
            .collect();
        let workspace = cx.weak_entity();
        let chosen = std::rc::Rc::new(chosen);
        let palette = self.palette.clone();
        palette.update(cx, |palette, cx| palette.set_query("", window, cx));
        let focus = palette.read(cx).focus_handle(cx);
        window.open_dialog(cx, move |dialog, window, cx| {
            window.focus(&focus, cx);
            let workspace = workspace.clone();
            let chosen = chosen.clone();
            dialog.close_button(false).p_0().child(
                Command::new(&palette)
                    .bordered(false)
                    .placeholder(placeholder)
                    .max_h(px(420.))
                    .items(items.clone())
                    .on_confirm(move |index, window, cx| {
                        let index = index.row;
                        let workspace = workspace.clone();
                        let chosen = chosen.clone();
                        window.close_dialog(cx);
                        window.defer(cx, move |window, cx| {
                            let _ =
                                workspace.update(cx, |this, cx| chosen(this, index, window, cx));
                        });
                    }),
            )
        });
    }

    fn on_go_to_symbol(&mut self, _: &GoToSymbol, window: &mut Window, cx: &mut Context<Self>) {
        self.symbol_picker(None, window, cx);
    }

    fn on_go_to_symbol_in_page(
        &mut self,
        _: &GoToSymbolInPage,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(id) = self.active_document(cx) {
            self.symbol_picker(Some(id), window, cx);
        }
    }

    /// Lists the sections, anchors and page titles matching what is typed, across the workspace
    /// or in `page`; choosing one goes there, recorded in back and forward history.
    fn symbol_picker(
        &mut self,
        page: Option<DocumentId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (command, placeholder) = match page {
            Some(_) => (
                ids::NAVIGATE_GO_TO_SYMBOL_IN_PAGE,
                "Go to a section or anchor in this page",
            ),
            None => (
                ids::NAVIGATE_GO_TO_SYMBOL,
                "Go to a section, anchor or page in the workspace",
            ),
        };
        let query = Rc::new(
            move |workspace: &mut Self, text: &str, window: &mut Window, cx: &mut Context<Self>| {
                let args = CommandArgs::Query {
                    query: text.to_owned(),
                    document: page,
                };
                match workspace.invoke(command, args, window, cx) {
                    Some(CommandOutcome::Symbols(found)) => found,
                    _ => Vec::new(),
                }
            },
        );
        // What the list shows, replaced as the query changes.
        let found = Rc::new(std::cell::RefCell::new(query(self, "", window, cx)));
        let workspace = cx.weak_entity();
        let palette = self.palette.clone();
        palette.update(cx, |palette, cx| palette.set_query("", window, cx));
        let focus = palette.read(cx).focus_handle(cx);
        window.open_dialog(cx, move |dialog, window, cx| {
            window.focus(&focus, cx);
            let items: Vec<CommandItem> = found
                .borrow()
                .iter()
                .map(|symbol| CommandItem::new().label(symbol_label(symbol)))
                .collect();
            let (queried, chosen) = (found.clone(), found.clone());
            let (asking, going) = (workspace.clone(), workspace.clone());
            let query = query.clone();
            dialog.close_button(false).p_0().child(
                Command::new(&palette)
                    .bordered(false)
                    .filterable(false)
                    .placeholder(placeholder)
                    .max_h(px(420.))
                    .items(items)
                    .on_query(move |text, window, cx| {
                        let _ = asking.update(cx, |this, cx| {
                            *queried.borrow_mut() = query(this, text, window, cx);
                        });
                        window.refresh();
                    })
                    .on_confirm(move |index, window, cx| {
                        let symbol = chosen.borrow().get(index.row).cloned();
                        window.close_dialog(cx);
                        let workspace = going.clone();
                        window.defer(cx, move |window, cx| {
                            let Some(symbol) = symbol else {
                                return;
                            };
                            let _ = workspace.update(cx, |this, cx| {
                                this.invoke(
                                    ids::NAVIGATE_GO_TO,
                                    CommandArgs::Position(symbol.position),
                                    window,
                                    cx,
                                );
                            });
                        });
                    }),
            )
        });
    }

    /// Asks where to write the active page's component as a book, then exports it.
    fn on_export_component_pdf(
        &mut self,
        _: &ExportComponentPdf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.export_component(
            ids::EXPORT_PDF_COMPONENT,
            "pdf",
            |target, output| pdf_export(target, None, output),
            window,
            cx,
        );
    }

    /// Asks where to write the active page's component as a Word book, then exports it.
    fn on_export_component_docx(
        &mut self,
        _: &ExportComponentDocx,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.export_component(ids::EXPORT_DOCX_COMPONENT, "docx", docx_export, window, cx);
    }

    /// Asks where to write the active page's component version (else the workspace's first),
    /// suggesting its name with `extension`, then runs `command` with what `args` makes.
    fn export_component(
        &mut self,
        command: adoc_engine::CommandId,
        extension: &str,
        args: impl FnOnce(ExportTarget, PathBuf) -> CommandArgs + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let engine = &self.app.read(cx).engine;
        let antora = &engine.workspace().antora;
        let active = engine
            .active()
            .and_then(|id| engine.document(id))
            .and_then(|document| antora.context_for_path(&document.path))
            .map(|context| (context.component, context.version));
        let Some((name, version)) = active.or_else(|| {
            antora
                .components()
                .next()
                .map(|component| (component.name.clone(), component.version.clone()))
        }) else {
            window.push_notification("The workspace has no Antora component to export.", cx);
            return;
        };
        let directory = engine.roots().first().cloned().unwrap_or_default();
        let suggested = Some(format!("{name}.{extension}"));
        let target = ExportTarget::Component { name, version };
        if self.protection_refused(&target, extension, window, cx) {
            return;
        }
        self.export_to(
            command,
            move |output| args(target, output),
            &directory,
            suggested,
            window,
            cx,
        );
    }

    /// Says, before asking where to save, when the pages an export of `target` to the format
    /// `extension` names ask for a read-only export it cannot carry, or one gives no policy:
    /// the engine's own decision, so nothing is asked that would only be refused. The editors
    /// are untouched either way.
    fn protection_refused(
        &self,
        target: &ExportTarget,
        extension: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let format = match extension {
            "pdf" => adoc_engine::ExportFormat::Pdf,
            "docx" => adoc_engine::ExportFormat::Docx,
            "html" => adoc_engine::ExportFormat::Html,
            "azw3" | "kfx" => adoc_engine::ExportFormat::Kindle,
            "epub" => adoc_engine::ExportFormat::Epub,
            "xml" => adoc_engine::ExportFormat::DocBook,
            _ => return false,
        };
        match self.app.read(cx).engine.export_protection(target, format) {
            Err(error @ adoc_engine::EngineError::ExportProtection(_)) => {
                window.push_notification(error.to_string(), cx);
                true
            }
            _ => false,
        }
    }

    /// Asks where to write `export`, starting in `directory` with `suggested`, then runs it
    /// with the path chosen as its output.
    fn export_to(
        &mut self,
        command: adoc_engine::CommandId,
        export: impl FnOnce(PathBuf) -> CommandArgs + 'static,
        directory: &Path,
        suggested: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let chosen = cx.prompt_for_new_path(directory, suggested.as_deref());
        cx.spawn_in(window, async move |this, cx| {
            let output = pickers::chosen(pickers::path(chosen.await), cx)?;
            this.update_in(cx, |this, window, cx| {
                this.invoke(command, export(output), window, cx);
                cx.notify();
            })
            .ok()
        })
        .detach();
    }

    /// Tells the user how an export went, with a button to open the file.
    fn export_finished(
        output: &Path,
        result: &Result<ExportSummary, String>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let message = export_message(output, result);
        match result {
            Ok(_) if opens_after_export(output) => {
                let path = output.to_path_buf();
                window.push_notification(
                    Notification::new().message(message).action(move |_, _, _| {
                        let path = path.clone();
                        Button::new("open-pdf")
                            .label("Open")
                            .on_click(move |_, _, cx| cx.open_with_system(&path))
                    }),
                    cx,
                );
            }
            _ => window.push_notification(message, cx),
        }
    }

    fn on_push(&mut self, _: &Push, window: &mut Window, cx: &mut Context<Self>) {
        self.invoke(ids::GIT_PUSH, CommandArgs::None, window, cx);
    }

    fn on_save_and_commit(
        &mut self,
        _: &SaveAndCommit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(id) = self.app.read(cx).engine.active() else {
            return;
        };
        if let Some(CommandOutcome::CommitDraft { message, paths }) = self.invoke(
            ids::GIT_SAVE_AND_COMMIT,
            CommandArgs::Document(id),
            window,
            cx,
        ) {
            self.open_commit_dialog(message, paths, window, cx);
        }
    }

    /// Opens the graph window, or brings it to the front when it is open already.
    fn on_show_graph(&mut self, _: &ShowGraph, window: &mut Window, cx: &mut Context<Self>) {
        self.invoke(ids::VIEW_GRAPH, CommandArgs::None, window, cx);
        self.open_graph_window(cx);
    }

    /// The graph window's view, opened or brought to the front.
    fn open_graph_window(&mut self, cx: &mut Context<Self>) -> Option<Entity<GraphView>> {
        if let Some((handle, view)) = &self.graph_window {
            if handle
                .update(cx, |_, window, _| window.activate_window())
                .is_ok()
            {
                return Some(view.clone());
            }
        }
        let opened = open_secondary_window(self.app.clone(), WindowKind::Graph, cx).and_then(
            |(handle, view)| view.downcast::<GraphView>().ok().map(|view| (handle, view)),
        );
        if let Some((_, view)) = &opened {
            let workspace = cx.weak_entity();
            view.update(cx, |view, _| view.set_workspace(workspace));
        }
        self.graph_window = opened;
        self.graph_window.as_ref().map(|(_, view)| view.clone())
    }

    /// Shows the Graph panel.
    fn on_show_local_graph(
        &mut self,
        _: &ShowLocalGraph,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.invoke(ids::VIEW_LOCAL_GRAPH, CommandArgs::None, window, cx);
        self.sidebar_tab = SidebarTab::Graph;
        cx.notify();
    }

    fn on_reset_graph_layout(
        &mut self,
        _: &ResetGraphLayout,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.invoke(ids::GRAPH_RESET_LAYOUT, CommandArgs::None, window, cx);
        let views = std::iter::once(self.graph.clone())
            .chain(self.graph_window.as_ref().map(|(_, view)| view.clone()));
        for view in views {
            view.update(cx, |view, cx| view.reset_layout(cx));
        }
    }

    /// Asks where to save the link graph as an image, and writes it there off the UI thread:
    /// the graph window's graph as it is drawn, else the workspace's laid out afresh with the
    /// `[graph]` settings, on the theme's background. A name ending in `.png` gets a PNG, any
    /// other an SVG.
    fn on_export_graph(&mut self, _: &ExportGraph, window: &mut Window, cx: &mut Context<Self>) {
        self.invoke(ids::GRAPH_EXPORT, CommandArgs::None, window, cx);
        let dark = cx.theme().mode.is_dark();
        let engine = &self.app.read(cx).engine;
        let settings = &engine.settings().graph;
        let style = adoc_engine::SvgStyle {
            colour_by: settings.colour_by,
            dark,
            groups: engine.graph_colour_groups(settings.colour_by),
        };
        // The window's drawing, else the snapshot to lay out on the worker.
        let source = match &self.graph_window {
            Some((_, view)) => Ok(view.read(cx).to_svg(dark, cx)),
            None => Err(engine.graph(&adoc_engine::GraphScope::Workspace, &settings.filter())),
        };
        let directory = engine.roots().first().cloned().unwrap_or_default();
        let chosen = cx.prompt_for_new_path(&directory, Some("graph.svg"));
        cx.spawn_in(window, async move |_, cx| {
            let output = pickers::chosen(pickers::path(chosen.await), cx)?;
            let written = cx
                .background_spawn({
                    let output = output.clone();
                    async move {
                        let svg = source.unwrap_or_else(|snapshot| {
                            adoc_engine::to_svg_laid_out(&snapshot, &style)
                        });
                        crate::graph_view::write_graph_image(&output, &svg)
                    }
                })
                .await;
            cx.update(|window, cx| {
                let name = output
                    .file_name()
                    .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
                match written {
                    Ok(()) => window.push_notification(
                        Notification::new()
                            .message(format!("Exported the graph to {name}."))
                            .action(move |_, _, _| {
                                let path = output.clone();
                                Button::new("open-graph-image")
                                    .label("Open")
                                    .on_click(move |_, _, cx| cx.open_with_system(&path))
                            }),
                        cx,
                    ),
                    Err(error) => window
                        .push_notification(format!("The graph could not be exported: {error}"), cx),
                }
            })
            .ok()
        })
        .detach();
    }

    /// Shows `path` in the graph window, selected.
    pub(crate) fn show_in_graph(&mut self, path: &Path, cx: &mut Context<Self>) {
        if let Some(view) = self.open_graph_window(cx) {
            let key = adoc_engine::GraphKey::File(std::sync::Arc::from(
                adoc_engine::normalize_path(path).as_path(),
            ));
            view.update(cx, |view, cx| view.reveal(&key, cx));
        }
    }

    /// Lists the references to the page at `path` in the Find References panel.
    pub(crate) fn find_references_to(&mut self, path: &Path, cx: &mut Context<Self>) {
        let found = self.app.update(cx, |app, cx| {
            let Ok(CommandOutcome::Opened(id)) = app.invoke(
                ids::DOCUMENT_OPEN,
                CommandArgs::Path(path.to_path_buf()),
                cx,
            ) else {
                return None;
            };
            match app.invoke(
                ids::NAVIGATE_FIND_REFERENCES,
                CommandArgs::Offset { id, offset: 0 },
                cx,
            ) {
                Ok(CommandOutcome::References(found)) => Some(found),
                _ => None,
            }
        });
        if let Some(found) = found {
            self.references
                .update(cx, |references, cx| references.show(found, cx));
            self.show_references = true;
            self.show_attribute = false;
            self.show_search = false;
            cx.notify();
        }
    }

    /// Shows `path` in the Files panel.
    pub(crate) fn reveal_path_in_files(&mut self, path: &Path, cx: &mut Context<Self>) {
        if self.files.update(cx, |files, cx| files.reveal(path, cx)) {
            self.sidebar_tab = SidebarTab::Files;
            cx.notify();
        }
    }

    /// The graph window's view, while it is open.
    #[cfg(test)]
    pub fn graph_window_for_test(
        &self,
    ) -> Option<&(gpui::WindowHandle<gpui_component::Root>, Entity<GraphView>)> {
        self.graph_window.as_ref()
    }

    /// The Graph panel's view, shown.
    #[cfg(test)]
    pub fn show_graph_panel_for_test(&mut self, cx: &mut Context<Self>) -> Entity<GraphView> {
        self.sidebar_tab = SidebarTab::Graph;
        cx.notify();
        self.graph.clone()
    }

    fn on_show_changes(&mut self, _: &ShowChanges, window: &mut Window, cx: &mut Context<Self>) {
        if !self.has_changes_panel(cx) {
            window.push_notification("No workspace folder is in a Git repository.", cx);
            return;
        }
        self.invoke(ids::GIT_SHOW_CHANGES, CommandArgs::None, window, cx);
        self.sidebar_tab = SidebarTab::Changes;
        cx.notify();
    }

    fn on_check_for_updates(
        &mut self,
        _: &CheckForUpdates,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(CommandOutcome::CheckForUpdates(feed)) =
            self.invoke(ids::APP_CHECK_FOR_UPDATES, CommandArgs::None, window, cx)
        {
            crate::updates::check(&self.app, &feed, true, window, cx);
        }
    }

    fn on_recover_unsaved(
        &mut self,
        _: &RecoverUnsaved,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(CommandOutcome::Recoverable(items)) =
            self.invoke(ids::DOCUMENT_RECOVER_UNSAVED, CommandArgs::None, window, cx)
        else {
            return;
        };
        if items.is_empty() {
            window.push_notification("There are no unsaved changes to recover.", cx);
            return;
        }
        let workspace = cx.weak_entity();
        crate::history_view::show_recovery(self.app.clone(), workspace, items, window, cx);
    }

    fn on_local_history(&mut self, _: &LocalHistory, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.active_document(cx) else {
            return;
        };
        let Some(CommandOutcome::LocalHistory { document, versions }) = self.invoke(
            ids::DOCUMENT_LOCAL_HISTORY,
            CommandArgs::Document(id),
            window,
            cx,
        ) else {
            return;
        };
        if versions.is_empty() {
            window.push_notification(
                "This page has no saved versions yet: each save keeps one.",
                cx,
            );
            return;
        }
        let workspace = cx.weak_entity();
        crate::history_view::show_history(
            self.app.clone(),
            workspace,
            document,
            versions,
            window,
            cx,
        );
    }

    fn on_show_diagnostics(
        &mut self,
        _: &ShowDiagnostics,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(CommandOutcome::Diagnostics(doctor)) =
            self.invoke(ids::APP_DIAGNOSTICS, CommandArgs::None, window, cx)
        {
            crate::diagnostics::show(*doctor, window, cx);
        }
    }

    fn on_show_documentation(
        &mut self,
        _: &ShowDocumentation,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(CommandOutcome::Url(url)) =
            self.invoke(ids::APP_DOCUMENTATION, CommandArgs::None, window, cx)
        {
            open_address(&url, window, cx);
        }
    }

    fn on_show_about(&mut self, _: &ShowAbout, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(CommandOutcome::About(about)) =
            self.invoke(ids::APP_ABOUT, CommandArgs::None, window, cx)
        {
            crate::about::show(*about, window, cx);
        }
    }

    #[cfg(test)]
    pub(crate) fn settings_window_for_test(
        &self,
    ) -> Option<gpui::WindowHandle<gpui_component::Root>> {
        self.settings_window
    }

    /// Opens the settings window, or brings it to the front when it is open already.
    fn on_open_settings(&mut self, _: &OpenSettings, window: &mut Window, cx: &mut Context<Self>) {
        self.invoke(ids::SETTINGS_OPEN, CommandArgs::None, window, cx);
        let shown = self.settings_window.is_some_and(|handle| {
            handle
                .update(cx, |_, window, _| window.activate_window())
                .is_ok()
        });
        if !shown {
            self.settings_window =
                open_secondary_window(self.app.clone(), WindowKind::Settings, cx)
                    .map(|(handle, _)| handle);
        }
    }

    fn on_open_settings_file(
        &mut self,
        _: &OpenSettingsFile,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_settings_file(window, cx);
    }

    pub(crate) fn open_settings_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(CommandOutcome::External(path)) =
            self.invoke(ids::SETTINGS_OPEN_FILE, CommandArgs::None, window, cx)
        {
            self.open_at(
                &path,
                SourceRange::default(),
                OpenDisposition::Persistent,
                window,
                cx,
            );
        }
    }

    fn on_reload_settings(
        &mut self,
        _: &ReloadSettings,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.invoke(ids::SETTINGS_RELOAD, CommandArgs::None, window, cx);
    }

    fn on_open_mirror(&mut self, _: &OpenMirrorWindow, _: &mut Window, cx: &mut Context<Self>) {
        open_secondary_window(self.app.clone(), WindowKind::Mirror, cx);
    }

    fn on_toggle_preview(
        &mut self,
        _: &TogglePreview,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.invoke(ids::VIEW_TOGGLE_PREVIEW, CommandArgs::None, window, cx);
    }

    fn on_detach_preview(
        &mut self,
        _: &DetachPreview,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.invoke(ids::VIEW_DETACH_PREVIEW, CommandArgs::None, window, cx);
    }

    fn on_toggle_preview_sync(
        &mut self,
        _: &TogglePreviewScrollSync,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.invoke(ids::VIEW_TOGGLE_SCROLL_SYNC, CommandArgs::None, window, cx);
    }

    fn on_toggle_pdf_preview(
        &mut self,
        _: &TogglePdfPreview,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.invoke(ids::VIEW_TOGGLE_PDF_PREVIEW, CommandArgs::None, window, cx);
    }

    fn on_toggle_pdf_window(
        &mut self,
        _: &TogglePdfWindow,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.invoke(ids::VIEW_TOGGLE_PDF_WINDOW, CommandArgs::None, window, cx);
    }

    /// Zooms the PDF preview, docked or in its own window, as a zoom key, menu or the palette
    /// asks (#420); with no PDF shown, the action goes on to whatever else handles it.
    fn zoom_pdf(&mut self, step: crate::preview::pdf::ZoomStep, cx: &mut Context<Self>) {
        let layout = self.app.read(cx).engine.preview_layout();
        if !(layout.visible && layout.pdf) {
            cx.propagate();
            return;
        }
        let preview = match &self.detached {
            Some((_, view)) if layout.detached => view.clone(),
            _ => self.preview.clone(),
        };
        preview.update(cx, |preview, cx| preview.zoom_pdf(step, cx));
    }

    fn on_zoom_in(
        &mut self,
        _: &crate::image_view::ZoomIn,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.zoom_pdf(crate::preview::pdf::ZoomStep::In, cx);
    }

    fn on_zoom_out(
        &mut self,
        _: &crate::image_view::ZoomOut,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.zoom_pdf(crate::preview::pdf::ZoomStep::Out, cx);
    }

    fn on_actual_size(
        &mut self,
        _: &crate::image_view::ActualSize,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let zoom = crate::preview::pdf::PdfZoom::Scale(1.0);
        self.zoom_pdf(crate::preview::pdf::ZoomStep::To(zoom), cx);
    }

    fn on_fit_to_window(
        &mut self,
        _: &crate::image_view::FitToWindow,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let zoom = crate::preview::pdf::PdfZoom::FitPage;
        self.zoom_pdf(crate::preview::pdf::ZoomStep::To(zoom), cx);
    }

    fn on_fit_width(
        &mut self,
        _: &crate::image_view::FitWidth,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let zoom = crate::preview::pdf::PdfZoom::FitWidth;
        self.zoom_pdf(crate::preview::pdf::ZoomStep::To(zoom), cx);
    }

    /// The title bar's preview buttons (#420): the rendered page, the PDF beside the editor and
    /// the PDF in its own window, each lit while it shows, and closing it when clicked again.
    fn render_preview_toggles(
        &self,
        layout: adoc_engine::PreviewLayout,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        use gpui_component::Selectable as _;
        let pdf = self
            .app
            .read(cx)
            .engine
            .commands()
            .get(ids::VIEW_TOGGLE_PDF_PREVIEW)
            .is_some();
        let toggle = |id: &'static str, label: &'static str, tooltip: &'static str| {
            Button::new(id)
                .ghost()
                .xsmall()
                .label(label)
                .tooltip(tooltip)
                .debug_selector(move || id.to_owned())
        };
        let shown = layout.visible && layout.pdf;
        h_flex()
            .gap_1()
            .child(
                toggle("title-preview", "Preview", "Toggle Preview")
                    .selected(layout.visible && !layout.pdf)
                    .on_click(cx.listener(|this, _, window, cx| {
                        let layout = this.app.read(cx).engine.preview_layout();
                        for &command in crate::preview::preview_commands(layout) {
                            this.invoke(command, CommandArgs::None, window, cx);
                        }
                    })),
            )
            .when(pdf, |toggles| {
                toggles
                    .child(
                        toggle("title-pdf", "PDF", "Toggle PDF Preview")
                            .selected(shown && !layout.detached)
                            .on_click(cx.listener(|this, _, window, cx| {
                                let layout = this.app.read(cx).engine.preview_layout();
                                for &command in crate::preview::docked_pdf_commands(layout) {
                                    this.invoke(command, CommandArgs::None, window, cx);
                                }
                            })),
                    )
                    .child(
                        toggle(
                            "title-pdf-window",
                            "PDF Window",
                            "Toggle PDF Preview Window",
                        )
                        .selected(shown && layout.detached)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.on_toggle_pdf_window(&TogglePdfWindow, window, cx);
                        })),
                    )
            })
    }

    fn on_retry_diagrams(
        &mut self,
        _: &RetryDiagrams,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.invoke(ids::PREVIEW_RETRY_DIAGRAMS, CommandArgs::None, window, cx);
    }

    fn on_pin_preview(&mut self, _: &PinPreview, window: &mut Window, cx: &mut Context<Self>) {
        self.invoke(ids::PREVIEW_PIN, CommandArgs::None, window, cx);
    }

    fn show_mode(
        &mut self,
        command: adoc_engine::CommandId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(id) = self.active_document(cx) {
            self.invoke(command, CommandArgs::Document(id), window, cx);
        }
    }

    fn on_show_source(&mut self, _: &ShowSource, window: &mut Window, cx: &mut Context<Self>) {
        self.show_mode(ids::VIEW_SHOW_SOURCE, window, cx);
    }

    fn on_show_visual(&mut self, _: &ShowVisual, window: &mut Window, cx: &mut Context<Self>) {
        self.show_mode(ids::VIEW_SHOW_VISUAL, window, cx);
    }

    fn on_show_split(&mut self, _: &ShowSplit, window: &mut Window, cx: &mut Context<Self>) {
        self.show_mode(ids::VIEW_SHOW_SPLIT, window, cx);
    }

    /// The active document's editor as its mode shows it: source, visual, or both.
    fn editor_area(&self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        if let Some(TabView::Image(image)) = self.tabs.get(self.active_tab) {
            return Some(image.clone().into_any_element());
        }
        let editor = self.active_editor().cloned()?;
        let id = editor.read(cx).document();
        let mode = self.app.read(cx).engine.editor_mode(id);
        let visual = self.visuals.get(&id).cloned();
        // Cached: they redraw when they change, not each time the window around them does.
        let fill = || gpui::StyleRefinement::default().size_full();
        Some(match (mode, visual) {
            (EditorMode::Visual, Some(visual)) => visual.cached(fill()).into_any_element(),
            (EditorMode::Split, Some(visual)) => h_resizable("source-visual")
                .child(resizable_panel().child(editor.cached(fill())))
                .child(resizable_panel().child(visual.cached(fill())))
                .into_any_element(),
            _ => editor.cached(fill()).into_any_element(),
        })
    }

    /// Source, Visual and Split buttons for the active document.
    fn render_modes(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        // Only an AsciiDoc page has a visual editor; an image has none of them.
        let image = matches!(self.active_item(cx), Some(TabItem::Image(_)));
        let page = !image
            && self.active_document(cx).is_none_or(|id| {
                self.app
                    .read(cx)
                    .engine
                    .document(id)
                    .is_some_and(|document| document.asciidoc)
            });
        if !page {
            return div().into_any_element();
        }
        let mode = self
            .active_document(cx)
            .map(|id| self.app.read(cx).engine.editor_mode(id))
            .unwrap_or_default();
        let button =
            |id: &'static str, label: &'static str, shown: EditorMode, cx: &mut Context<Self>| {
                let command = match shown {
                    EditorMode::Source => ids::VIEW_SHOW_SOURCE,
                    EditorMode::Visual => ids::VIEW_SHOW_VISUAL,
                    EditorMode::Split => ids::VIEW_SHOW_SPLIT,
                };
                let button = Button::new(id).xsmall().label(label).on_click(
                    cx.listener(move |this, _, window, cx| this.show_mode(command, window, cx)),
                );
                if mode == shown {
                    button.primary()
                } else {
                    button.ghost()
                }
            };
        h_flex()
            .debug_selector(|| "editor-modes".to_owned())
            .gap_1()
            .px_2()
            .child(button("mode-source", "Source", EditorMode::Source, cx))
            .child(button("mode-visual", "Visual", EditorMode::Visual, cx))
            .child(button("mode-split", "Split", EditorMode::Split, cx))
            .into_any_element()
    }

    fn on_palette(&mut self, _: &CommandPalette, window: &mut Window, cx: &mut Context<Self>) {
        // Every item's action runs once the palette has closed and handed focus back, from
        // `on_confirm`. Dispatched from the palette's own field, inside the dialog layer that
        // `Root` draws beside this view, it would reach neither the workspace nor an editor.
        let mut actions: Vec<Box<dyn gpui::Action>> = Vec::new();
        let keymap = self.app.read(cx).engine.keymap();
        let mut items: Vec<CommandItem> = palette_commands(&self.app.read(cx).engine)
            .into_iter()
            .filter_map(|spec| {
                actions.push(action_for(spec.id)?);
                let item = CommandItem::new()
                    .label(spec.title)
                    .keywords([spec.id.as_str()]);
                Some(
                    match keymap
                        .keys(spec.id)
                        .filter(|_| !unbound_here(&keymap, spec.id))
                    {
                        Some(keys) => with_keys(item, spec, keys.to_owned()),
                        None => item,
                    },
                )
            })
            .collect();
        let zoom = crate::menus::can_zoom(&self.app.read(cx).engine);
        items.extend(
            UI_ACTIONS
                .iter()
                .enumerate()
                // The zoom commands only while an image or the PDF preview is shown.
                .filter(|(index, _)| zoom || !ZOOM_UI_ACTIONS.contains(index))
                .map(|(index, (title, _))| {
                    actions.push(ui_action(index));
                    CommandItem::new().label(*title)
                }),
        );
        let palette = self.palette.clone();
        palette.update(cx, |palette, cx| palette.set_query("", window, cx));
        let focus = palette.read(cx).focus_handle(cx);
        window.open_dialog(cx, move |dialog, window, cx| {
            window.focus(&focus, cx);
            dialog.close_button(false).p_0().child(
                Command::new(&palette)
                    .bordered(false)
                    .placeholder("Run a command…")
                    .max_h(px(420.))
                    .items(items.clone())
                    .on_confirm({
                        let actions: Vec<Box<dyn gpui::Action>> =
                            actions.iter().map(|action| action.boxed_clone()).collect();
                        move |index, window, cx| {
                            let Some(action) = actions.get(index.row) else {
                                return;
                            };
                            let action = action.boxed_clone();
                            window.close_dialog(cx);
                            window.defer(cx, move |window, cx| window.dispatch_action(action, cx));
                        }
                    }),
            )
        });
    }

    // --- rendering ---------------------------------------------------------------------------

    fn render_tree(
        &self,
        state: &Entity<TreeState>,
        id: &'static str,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let workspace = cx.weak_entity();
        let panel_space = div().id(id).size_full().child(
            tree(state, move |index, entry, _selected, _window, cx| {
                // The id and label only: a folder's item owns its whole subtree.
                let item = RowItem::of(entry.item());
                let icon = if entry.is_folder() {
                    if entry.is_expanded() {
                        IconName::FolderOpen
                    } else {
                        IconName::Folder
                    }
                } else {
                    IconName::File
                };
                let workspace = workspace.clone();
                // Pages and the Outline's sections drag into an editor as xrefs.
                let drag = matches!(id, "nav" | "families" | "outline")
                    .then(|| sidebar::parse_target(&item.id))
                    .flatten()
                    .map(|target| sidebar::DraggedLink {
                        section: (id == "outline").then_some(target.range),
                        path: target.path,
                        label: item.label.clone(),
                    });
                ListItem::new(index)
                    .w_full()
                    .rounded(cx.theme().radius)
                    .py_0p5()
                    .px_2()
                    .pl(px(14.) * entry.depth() + px(8.))
                    .child(
                        h_flex()
                            .gap_2()
                            .w_full()
                            .min_w_0()
                            .text_sm()
                            .child(icon)
                            .child(tree_label(id, index, item.label.clone())),
                    )
                    .when_some(drag, |row, link| {
                        row.on_drag(link, |link, _, _, cx| cx.new(|_| link.clone()))
                    })
                    .on_click(move |event, window, cx| {
                        let Some(target) = sidebar::parse_target(&item.id) else {
                            return;
                        };
                        // A double-click keeps the page open; the outline only moves the caret.
                        let keep = event.click_count() > 1 && id != "outline";
                        if let Some(workspace) = workspace.upgrade() {
                            workspace.update(cx, |workspace, cx| {
                                workspace.open_at(
                                    &target.path,
                                    target.range,
                                    OpenDisposition::Preview,
                                    window,
                                    cx,
                                );
                                if keep {
                                    workspace.on_keep_open(&KeepOpen, window, cx);
                                }
                            });
                        }
                    })
            })
            .when_some(expansion_panel(id), |tree, panel| {
                let app = self.app.clone();
                let workspace = cx.weak_entity();
                tree.context_menu(move |_, entry, menu, _, cx| {
                    file_actions::sidebar_row_menu(
                        menu,
                        panel,
                        &entry.item().id,
                        &workspace,
                        &app,
                        cx,
                    )
                })
            })
            .text_sm(),
        );
        // The panel's space below its rows offers the same menu.
        match expansion_panel(id) {
            Some(panel) => {
                let app = self.app.clone();
                let keyboard_menu = self
                    .sidebar_menu
                    .as_ref()
                    .filter(|(open, _, _)| *open == panel)
                    .map(|(_, menu, _)| menu.clone());
                panel_space
                    .relative()
                    .when_some(keyboard_menu, |panel_space, menu| {
                        panel_space.child(gpui::deferred(
                            gpui::anchored()
                                .snap_to_window_with_margin(px(8.))
                                .child(div().occlude().child(menu)),
                        ))
                    })
                    .context_menu(move |menu, _, cx| expansion_menu(menu, panel, &app, cx))
                    .into_any_element()
            }
            None => panel_space.into_any_element(),
        }
    }

    fn render_sidebar(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let git = self.has_changes_panel(cx);
        if !git && self.sidebar_tab == SidebarTab::Changes {
            self.sidebar_tab = SidebarTab::Navigation;
        }
        let mut panels = vec![
            (SidebarTab::Navigation, "Navigation".to_owned()),
            (SidebarTab::Families, "Modules".to_owned()),
            (SidebarTab::Files, "Files".to_owned()),
            (
                SidebarTab::Problems,
                format!("Problems ({})", self.problem_count),
            ),
            (SidebarTab::Quality, "Quality".to_owned()),
        ];
        if git {
            panels.push((SidebarTab::Changes, "Changes".to_owned()));
        }
        panels.push((SidebarTab::Graph, "Graph".to_owned()));
        if self.app.read(cx).engine.impact_inspection().is_some() {
            panels.push((SidebarTab::Impact, "Impact".to_owned()));
        }
        if self.app.read(cx).engine.site_build().is_some() {
            panels.push((SidebarTab::Build, "Build".to_owned()));
        }
        if self.app.read(cx).engine.in_session() {
            panels.push((SidebarTab::Session, "Session".to_owned()));
        }
        if self.offers_comments(cx) {
            let count = self.active_document(cx).map_or(0, |document| {
                self.app.read(cx).engine.comments(document).len()
            });
            panels.push((SidebarTab::Comments, format!("Comments ({count})")));
        }
        let selected = panels
            .iter()
            .position(|(tab, _)| *tab == self.sidebar_tab)
            .unwrap_or(0);
        let content = match self.sidebar_tab {
            SidebarTab::Navigation => {
                let header = self.version_header(cx);
                v_flex()
                    .size_full()
                    .children(header)
                    .child(div().flex_1().min_h_0().child(self.render_tree(
                        &self.navigation.clone(),
                        "nav",
                        cx,
                    )))
                    .into_any_element()
            }
            SidebarTab::Families => self
                .render_tree(&self.families.clone(), "families", cx)
                .into_any_element(),
            SidebarTab::Files => self.files.clone().into_any_element(),
            SidebarTab::Problems => self.render_problems(cx),
            SidebarTab::Quality => {
                if self.quality_outdated {
                    self.quality = crate::quality_view::Overview::of(&self.app.read(cx).engine);
                    self.quality_outdated = false;
                }
                crate::quality_view::render(&self.quality, cx.weak_entity(), cx)
            }
            SidebarTab::Changes => self.render_changes(cx),
            SidebarTab::Graph => self.graph.clone().into_any_element(),
            SidebarTab::Build => self.render_build(cx),
            SidebarTab::Impact => self.render_impact(cx),
            SidebarTab::Session => self.render_session(cx),
            SidebarTab::Comments => self.render_comments(cx),
        };
        v_flex()
            .size_full()
            .bg(cx.theme().sidebar)
            .text_color(cx.theme().sidebar_foreground)
            .child(
                TabBar::new("sidebar-tabs")
                    .underline()
                    .small()
                    .selected_index(selected)
                    .children(
                        panels
                            .iter()
                            .map(|(_, label)| Tab::new().label(label.clone())),
                    )
                    .on_click(cx.listener(move |this, index: &usize, _, cx| {
                        if let Some((tab, _)) = panels.get(*index) {
                            this.sidebar_tab = *tab;
                        }
                        cx.notify();
                    })),
            )
            .child(div().flex_1().min_h_0().child(content))
    }

    /// Scrolls the tab strip to the active tab over the next two frames. GPUI places a tracked
    /// item from the previous frame's layout, which a change of tabs or widths has just made
    /// stale, so the request is made again once a frame has been laid out after the change.
    fn reveal_active_tab(&self, cx: &mut Context<Self>) {
        self.tab_reveals.set(2);
        cx.notify();
    }

    /// Where the active tab is in the tab strip, which shows the engine's tabs in order.
    fn strip_index(&self, cx: &App) -> usize {
        let engine = &self.app.read(cx).engine;
        engine
            .active_item()
            .and_then(|active| engine.tab_order().iter().position(|item| *item == active))
            .unwrap_or(0)
    }

    /// Whether the active tab lies within the tab strip's visible width.
    #[cfg(test)]
    pub(crate) fn active_tab_visible_for_test(&self, cx: &App) -> Option<bool> {
        let viewport = self.tab_scroll.bounds();
        // Item bounds are laid out unscrolled; a tab wider than the strip shows its start.
        let tab = self.tab_scroll.bounds_for_item(self.strip_index(cx))?;
        let left = tab.left() + self.tab_scroll.offset().x;
        let right = (left + tab.size.width).min(left + viewport.size.width);
        Some(left >= viewport.left() - px(1.) && right <= viewport.right() + px(1.))
    }

    fn render_tabs(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let reveals = self.tab_reveals.get();
        if reveals > 0 {
            self.tab_reveals.set(reveals - 1);
            self.tab_scroll.scroll_to_item(self.strip_index(cx));
            if reveals > 1 {
                window.request_animation_frame();
            }
        }
        let engine = &self.app.read(cx).engine;
        let target = self.tab_menu_target.clone();
        // The engine's tabs, every one, though only those shown yet have a view.
        let tabs: Vec<Tab> = engine
            .tab_order()
            .iter()
            .copied()
            .enumerate()
            .map(|(ix, id)| {
                let name = self.item_name(id, cx);
                let dirty = id
                    .document()
                    .and_then(|document| engine.document(document))
                    .is_some_and(|document| document.dirty);
                // An image's tab says so, and names the file in full on hover.
                let image_path = id
                    .image()
                    .and_then(|image| engine.image(image))
                    .map(|image| SharedString::from(image.path.display().to_string()));
                let preview = engine.is_preview(id);
                let pinned = engine.is_pinned(id);
                let target = target.clone();
                let aria = match (preview, image_path.is_some()) {
                    (true, true) => format!("{name}, image, preview tab"),
                    (true, false) => format!("{name}, preview tab"),
                    (false, true) => format!("{name}, image"),
                    (false, false) => name.clone(),
                };
                let aria = if pinned {
                    format!("{aria}, pinned")
                } else {
                    aria
                };
                let dragged = DraggedTab {
                    item: id,
                    label: name.clone().into(),
                };
                Tab::new()
                    .aria_label(aria)
                    .label(if dirty { format!("● {name}") } else { name })
                    .when(image_path.is_some(), |tab| {
                        tab.icon(gpui_kit_assets::IconName::Image)
                    })
                    .debug_selector(move || format!("editor-tab-{ix}"))
                    .on_mouse_down(gpui::MouseButton::Right, move |_, _, _| {
                        target.set(Some(id));
                    })
                    .when(!preview, |tab| match image_path.clone() {
                        Some(path) => tab.tooltip(move |window, cx| {
                            Tooltip::new(path.clone()).build(window, cx)
                        }),
                        None => tab,
                    })
                    // A preview tab: italic, and a double-click keeps it open.
                    .when(preview, |tab| {
                        let path = image_path.clone();
                        tab.italic()
                            .tooltip(move |window, cx| {
                                let path = path.clone();
                                Tooltip::element(move |_, _| {
                                    v_flex()
                                        .debug_selector(|| "preview-tab-tooltip".to_owned())
                                        .children(path.clone())
                                        .child(PREVIEW_TAB_TOOLTIP)
                                })
                                .build(window, cx)
                            })
                            // In the capture phase: the tab's contents take the bubbling one.
                            .capture_any_mouse_down(cx.listener(
                                move |this, event: &gpui::MouseDownEvent, window, cx| {
                                    if event.button == gpui::MouseButton::Left
                                        && event.click_count > 1
                                    {
                                        this.invoke(
                                            ids::DOCUMENT_KEEP_OPEN,
                                            item_args(id),
                                            window,
                                            cx,
                                        );
                                    }
                                },
                            ))
                    })
                    // Dropped on another tab, a dragged one takes its place.
                    .on_drag(dragged, |tab, _, _, cx| cx.new(|_| tab.clone()))
                    .drag_over::<DraggedTab>(|style, _, _, cx| style.bg(cx.theme().drop_target))
                    .on_drop(cx.listener(move |this, dragged: &DraggedTab, window, cx| {
                        this.invoke(
                            ids::DOCUMENT_MOVE_TAB,
                            CommandArgs::MoveTab {
                                item: dragged.item,
                                to: ix,
                            },
                            window,
                            cx,
                        );
                    }))
                    // A pinned tab has its pin, which unpins it, in place of the X.
                    .suffix(if pinned {
                        Button::new(("unpin-tab", ix))
                            .icon(gpui_kit_assets::IconName::Pin)
                            .ghost()
                            .xsmall()
                            .tab_stop(false)
                            .debug_selector(move || format!("tab-unpin-{ix}"))
                            .tooltip("Unpin Tab")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.invoke(ids::DOCUMENT_UNPIN_TAB, item_args(id), window, cx);
                            }))
                    } else {
                        Button::new(("close-tab", ix))
                            .icon(IconName::Close)
                            .ghost()
                            .xsmall()
                            .tab_stop(false)
                            .debug_selector(move || format!("tab-close-{ix}"))
                            .tooltip("Close")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                // Not also a click on the tab, which would select another.
                                cx.stop_propagation();
                                this.close_tabs(ids::DOCUMENT_CLOSE, id, window, cx);
                            }))
                    })
            })
            .collect();
        let (back, forward) = (engine.can_go_back(), engine.can_go_forward());
        let arrows = h_flex()
            .px_1()
            .child(
                Button::new("tab-bar-back")
                    .icon(IconName::ArrowLeft)
                    .ghost()
                    .xsmall()
                    .disabled(!back)
                    .tooltip("Go Back")
                    .debug_selector(|| "tab-bar-back".to_owned())
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.invoke(ids::NAVIGATE_BACK, CommandArgs::None, window, cx);
                    })),
            )
            .child(
                Button::new("tab-bar-forward")
                    .icon(IconName::ArrowRight)
                    .ghost()
                    .xsmall()
                    .disabled(!forward)
                    .tooltip("Go Forward")
                    .debug_selector(|| "tab-bar-forward".to_owned())
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.invoke(ids::NAVIGATE_FORWARD, CommandArgs::None, window, cx);
                    })),
            );
        let bar = TabBar::new("editor-tabs")
            .prefix(arrows)
            .track_scroll(&self.tab_scroll)
            .selected_index(self.strip_index(cx))
            .children(tabs)
            .on_click(cx.listener(|this, index: &usize, window, cx| {
                let Some(item) = this.app.read(cx).engine.tab_order().get(*index).copied() else {
                    return;
                };
                this.app.update(cx, |app, cx| {
                    app.engine.activate(item);
                    app.drain(cx);
                });
                this.follow_active(window, cx);
                cx.notify();
            }));
        let target = self.tab_menu_target.clone();
        let app = self.app.clone();
        let workspace = cx.entity().downgrade();
        div()
            .id("editor-tab-strip")
            // Cleared first, then set by the tab under the pointer, if any.
            .capture_any_mouse_down({
                let target = target.clone();
                move |_, _, _| target.set(None)
            })
            .child(bar)
            .context_menu(move |menu, _, cx| {
                let target = target.get();
                let engine = &app.read(cx).engine;
                let entries: &[(&str, adoc_engine::CommandId, Box<dyn gpui::Action>)] = &[
                    ("Close", ids::DOCUMENT_CLOSE, Box::new(CloseDocument)),
                    (
                        "Close Others",
                        ids::DOCUMENT_CLOSE_OTHERS,
                        Box::new(CloseOthers),
                    ),
                    ("Close Left", ids::DOCUMENT_CLOSE_LEFT, Box::new(CloseLeft)),
                    (
                        "Close Right",
                        ids::DOCUMENT_CLOSE_RIGHT,
                        Box::new(CloseRight),
                    ),
                    (
                        "Close Clean",
                        ids::DOCUMENT_CLOSE_CLEAN,
                        Box::new(CloseClean),
                    ),
                    ("Close All", ids::DOCUMENT_CLOSE_ALL, Box::new(CloseAll)),
                ];
                // Over the empty strip, only the commands that need no tab, on the active one.
                let tab = target.or_else(|| engine.active_item());
                let Some(tab) = tab else {
                    return menu;
                };
                // A page can be shown in the graph window, from the end of the menu.
                let page = target
                    .and_then(TabItem::document)
                    .and_then(|id| engine.document(id))
                    .filter(|document| document.asciidoc && !document.untitled)
                    .map(|document| document.path.clone());
                // Any file a tab shows can be deleted, once there is somewhere to keep it.
                let deletable = target
                    .and_then(|target| match target {
                        TabItem::Document(id) => engine
                            .document(id)
                            .filter(|document| !document.untitled)
                            .map(|document| document.path.clone()),
                        TabItem::Image(id) => engine.image(id).map(|image| image.path.clone()),
                    })
                    .filter(|_| engine.can_delete_files());
                let deleted_in = workspace.clone();
                let menu = match target {
                    Some(target) => {
                        let app = app.clone();
                        menu.item(
                            PopupMenuItem::new("Keep Open")
                                .action(Box::new(KeepOpen))
                                .disabled(!engine.is_preview(target))
                                .on_click(move |_, _, cx| {
                                    app.update(cx, |app, cx| {
                                        let _ = app.invoke(
                                            ids::DOCUMENT_KEEP_OPEN,
                                            item_args(target),
                                            cx,
                                        );
                                    });
                                }),
                        )
                        .separator()
                    }
                    None => menu,
                };
                let shown_in = workspace.clone();
                let menu = entries
                    .iter()
                    .filter(|(_, command, _)| {
                        target.is_some()
                            || matches!(
                                *command,
                                ids::DOCUMENT_CLOSE_CLEAN | ids::DOCUMENT_CLOSE_ALL
                            )
                    })
                    .fold(menu, |menu, (label, command, action)| {
                        let command = *command;
                        let workspace = workspace.clone();
                        menu.item(
                            PopupMenuItem::new(*label)
                                .action(action.boxed_clone())
                                .disabled(engine.closed_by(command, tab).is_empty())
                                .on_click(move |_, window, cx| {
                                    let _ = workspace.update(cx, |this, cx| {
                                        this.close_tabs(command, tab, window, cx);
                                    });
                                }),
                        )
                    });
                let menu = match (target, workspace.upgrade()) {
                    (Some(target), Some(view)) => {
                        let view = view.read(cx);
                        let (path, relative, revealable) = (
                            view.tab_path(target, cx).is_some(),
                            view.tab_relative_path(target, cx).is_some(),
                            view.can_reveal_in_navigation(target, cx),
                        );
                        let (label, command, action): (_, _, Box<dyn gpui::Action>) =
                            if engine.is_pinned(target) {
                                ("Unpin Tab", ids::DOCUMENT_UNPIN_TAB, Box::new(UnpinTab))
                            } else {
                                ("Pin Tab", ids::DOCUMENT_PIN_TAB, Box::new(PinTab))
                            };
                        let [pinned_in, copied_in, relative_in, revealed_in] =
                            [(); 4].map(|()| workspace.clone());
                        menu.separator()
                            .item(PopupMenuItem::new(label).action(action).on_click(
                                move |_, window, cx| {
                                    let _ = pinned_in.update(cx, |this, cx| {
                                        this.invoke(command, item_args(target), window, cx);
                                    });
                                },
                            ))
                            .separator()
                            .item(PopupMenuItem::new("Copy Path").disabled(!path).on_click(
                                move |_, _, cx| {
                                    let _ = copied_in.update(cx, |this, cx| {
                                        this.copy_tab_path(target, false, cx);
                                    });
                                },
                            ))
                            .item(
                                PopupMenuItem::new("Copy Relative Path")
                                    .disabled(!relative)
                                    .on_click(move |_, _, cx| {
                                        let _ = relative_in.update(cx, |this, cx| {
                                            this.copy_tab_path(target, true, cx);
                                        });
                                    }),
                            )
                            .item(
                                PopupMenuItem::new("Reveal in Navigation")
                                    .disabled(!revealable)
                                    .on_click(move |_, _, cx| {
                                        let _ = revealed_in.update(cx, |this, cx| {
                                            this.reveal_tab_in_navigation(target, cx);
                                        });
                                    }),
                            )
                    }
                    _ => menu,
                };
                let menu = match page {
                    Some(page) => {
                        let (inspected_in, inspected) = (shown_in.clone(), page.clone());
                        menu.separator()
                            .item(
                                PopupMenuItem::new("Show in Graph").on_click(move |_, _, cx| {
                                    let _ = shown_in.update(cx, |workspace, cx| {
                                        workspace.show_in_graph(&page, cx);
                                    });
                                }),
                            )
                            .item(
                                PopupMenuItem::new("Inspect Impact").on_click(move |_, _, cx| {
                                    let _ = inspected_in.update(cx, |workspace, cx| {
                                        workspace.inspect_impact_of(&inspected, cx);
                                    });
                                }),
                            )
                    }
                    None => menu,
                };
                match deletable {
                    Some(path) => menu.separator().item(
                        PopupMenuItem::new("Delete File…")
                            .action(Box::new(DeleteFile))
                            .on_click(move |_, window, cx| {
                                let _ = deleted_in.update(cx, |workspace, cx| {
                                    workspace.confirm_delete(&path, window, cx);
                                });
                            }),
                    ),
                    None => menu,
                }
            })
    }

    /// The zero-based line and column (in characters, as the source editor counts them) of the
    /// caret the user is working with: the visual editor's in Visual mode, or in Split mode while
    /// it has focus, otherwise the source editor's.
    /// The visual editor of document `id` when it, rather than the source editor, holds the
    /// caret: always in Visual mode, and in Split mode while it has focus.
    fn caret_visual(
        &self,
        id: DocumentId,
        window: &Window,
        cx: &App,
    ) -> Option<&Entity<VisualView>> {
        let engine = &self.app.read(cx).engine;
        self.visuals
            .get(&id)
            .filter(|visual| match engine.editor_mode(id) {
                EditorMode::Visual => true,
                EditorMode::Split => visual.read(cx).focus_handle(cx).is_focused(window),
                EditorMode::Source => false,
            })
    }

    pub(crate) fn caret_line_column(&self, window: &Window, cx: &App) -> Option<(u32, u32)> {
        let editor = self.active_editor()?.read(cx);
        let id = editor.document();
        let engine = &self.app.read(cx).engine;
        let Some(visual) = self.caret_visual(id, window, cx) else {
            return Some(editor.cursor_line_column(cx));
        };
        let text = &engine.document(id)?.text;
        let offset = visual.read(cx).selection().head.min(text.len());
        let line = text.byte_to_line_idx(offset, ropey::LineType::LF_CR);
        let start = text.line_to_byte_idx(line, ropey::LineType::LF_CR);
        let column = text.byte_to_char_idx(offset) - text.byte_to_char_idx(start);
        Some((
            u32::try_from(line).unwrap_or(u32::MAX),
            u32::try_from(column).unwrap_or(u32::MAX),
        ))
    }

    /// The words of the active page, and of the selection while there is one: `120 words · 1
    /// min read`, or `12 of 120 words`.
    fn word_count(&self, window: &Window, cx: &App) -> Option<(String, String)> {
        let editor = self.active_editor()?.read(cx);
        let id = editor.document();
        let engine = &self.app.read(cx).engine;
        let count = engine.word_count(id)?;
        let selection = match self.caret_visual(id, window, cx) {
            Some(visual) => {
                let selection = visual.read(cx).selection();
                selection.start()..selection.end()
            }
            None => editor.selection(cx),
        };
        // Counted again only when the page or the selection changes, not on every frame.
        let selected = (!selection.is_empty())
            .then(|| {
                let key = (
                    id,
                    engine.document(id)?.version,
                    selection.start,
                    selection.end,
                );
                if let Some((counted, words)) = self.selection_words.get() {
                    if counted == key {
                        return Some(words);
                    }
                }
                let words = count_words(
                    &engine.text_in(id, SourceRange::new(selection.start, selection.end))?,
                );
                self.selection_words.set(Some((key, words)));
                Some(words)
            })
            .flatten();
        let words = |count: usize| if count == 1 { "word" } else { "words" };
        Some(match selected {
            Some(selected) => (
                format!("status-words-{selected}-of-{}", count.words),
                format!("{selected} of {} {}", count.words, words(count.words)),
            ),
            None if count.minutes == 0 => (
                format!("status-words-{}", count.words),
                format!("{} {}", count.words, words(count.words)),
            ),
            None => (
                format!("status-words-{}", count.words),
                format!(
                    "{} {} · {} min read",
                    count.words,
                    words(count.words),
                    count.minutes
                ),
            ),
        })
    }

    fn render_status(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let caret = self.caret_line_column(window, cx);
        let words = self.word_count(window, cx);
        let engine = &self.app.read(cx).engine;
        let roots = engine.roots();
        let (location, path, file) = match self.active_editor() {
            Some(editor) => {
                let editor = editor.read(cx);
                let id = editor.document();
                let document = engine.document(id);
                let position =
                    caret.map(|(line, column)| format!("Ln {}, Col {}", line + 1, column + 1));
                let path = document.map(|document| sidebar::display_path(&document.path, roots));
                (
                    position,
                    path,
                    document.map(|document| document.path.clone()),
                )
            }
            // An image: its path, as for a page.
            None => match self.active_item(cx).and_then(TabItem::image) {
                Some(id) => {
                    let file = engine.image(id).map(|image| image.path.clone());
                    let path = file
                        .as_deref()
                        .map(|file| sidebar::display_path(file, roots));
                    (None, path, file)
                }
                None => (None, None, None),
            },
        };
        // The branch of the active document's repository, else of the first root's.
        let repository = file
            .as_deref()
            .or(roots.first().map(std::path::PathBuf::as_path))
            .and_then(|path| engine.git().repository_for(path));
        let branch = repository.map(|repository| repository.head.to_string());
        // Commits not yet pushed: `main ↑2`.
        let ahead = repository
            .and_then(|repository| repository.ahead)
            .map(|ahead| format!(" ↑{ahead}"))
            .unwrap_or_default();
        // The component version of the active page: `product@2.0 · main`.
        let badge = file.as_deref().and_then(|path| engine.version_badge(path));
        let indexing = engine.is_indexing();
        // A shared page: whose it is, what this participant may do, and whether it is saved.
        let shared = self.active_editor().and_then(|editor| {
            let id = editor.read(cx).document();
            let (_, _, role) = engine.shared_file(id)?;
            let who = match role {
                adoc_engine::SharedRole::Host => "Shared by you",
                adoc_engine::SharedRole::Guest { can_edit: true } => "Shared · Editor",
                adoc_engine::SharedRole::Guest { can_edit: false } => {
                    if engine.session_connected() {
                        "Shared · read only"
                    } else {
                        "Shared · disconnected"
                    }
                }
            };
            let state = engine
                .shared_save_state(id)
                .map(|state| collaboration::save_state_label(&state))
                .unwrap_or_default();
            Some(format!("{who} · {state}"))
        });
        // The comment or suggestion at the caret, if any (#762, #763).
        let comment = self.comment_at_caret(cx);
        // Whom this participant follows (#767).
        let following = engine.following().and_then(|leader| {
            let name = engine
                .participants()
                .into_iter()
                .find(|participant| participant.peer == leader)?
                .name;
            Some(format!("Following {name}"))
        });
        let authoring = engine
            .authoring_profile()
            .map(|profile| format!("Profile: {}", profile.name));
        StatusBar::new()
            .left(
                div()
                    .text_xs()
                    .child(path.unwrap_or_else(|| "No document".to_owned())),
            )
            .when_some(badge.clone(), |bar, badge| {
                let selector = format!("status-version-{badge}");
                bar.left(
                    div()
                        .debug_selector(move || selector)
                        .text_xs()
                        .child(badge),
                )
            })
            .when_some(branch, |bar, branch| {
                let selector = format!("status-branch-{branch}");
                let label = if badge.is_some() {
                    format!("· {branch}{ahead}")
                } else {
                    format!("⎇ {branch}{ahead}")
                };
                bar.left(
                    div()
                        .debug_selector(move || selector)
                        .text_xs()
                        .child(label),
                )
            })
            .when_some(shared, |bar, shared| {
                bar.left(
                    div()
                        .debug_selector(|| "status-shared".to_owned())
                        .text_xs()
                        .child(shared),
                )
            })
            .when_some(comment, |bar, (selector, comment)| {
                bar.left(
                    div()
                        .debug_selector(move || selector.to_owned())
                        .text_xs()
                        .child(comment),
                )
            })
            .when_some(following, |bar, following| {
                bar.left(
                    div()
                        .debug_selector(|| "status-following".to_owned())
                        .text_xs()
                        .child(following),
                )
            })
            .when_some(authoring, |bar, authoring| {
                // Pages are read with the profile's attributes: said where it is always seen,
                // and a click changes it.
                bar.left(
                    div()
                        .id("status-authoring")
                        .debug_selector(|| "status-authoring".to_owned())
                        .text_xs()
                        .cursor_pointer()
                        .child(authoring)
                        .on_click(|_, window, cx| {
                            window.dispatch_action(
                                Box::new(crate::editor::bindings::SelectAuthoringProfile),
                                cx,
                            );
                        }),
                )
            })
            .when(indexing, |bar| bar.left(div().text_xs().child("Indexing…")))
            .when(engine.is_exporting(), |bar| {
                bar.left(div().text_xs().child("Exporting PDF…"))
            })
            .when_some(words, |bar, (selector, words)| {
                bar.right(
                    div()
                        .debug_selector(move || selector)
                        .text_xs()
                        .child(words),
                )
            })
            .right(
                div()
                    .text_xs()
                    .child(format!("{} problem(s)", self.problem_count)),
            )
            .right(div().text_xs().child(location.unwrap_or_default()))
    }
}

impl Focusable for WorkspaceView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for WorkspaceView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        crate::renders::rendered(crate::renders::View::Workspace);
        let _timed = crate::typing_bench::timed("render.workspace");
        self.refresh_outline(cx);
        let (can_back, can_forward, title) = {
            let engine = &self.app.read(cx).engine;
            let title = engine
                .roots()
                .first()
                .and_then(|root| root.file_name())
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| "AdocFoundry".to_owned());
            (engine.can_go_back(), engine.can_go_forward(), title)
        };
        let editor = self.editor_area(cx);
        let has_tabs = !self.app.read(cx).engine.tab_order().is_empty();
        let show_search = self.show_search;
        let show_references = self.show_references;
        let show_attribute = self.show_attribute;
        let layout = self.app.read(cx).engine.preview_layout();
        let docked_preview = (layout.visible && !layout.detached).then(|| self.preview.clone());
        let center = v_flex()
            .size_full()
            .when(has_tabs, |center| {
                center.child(
                    h_flex()
                        .items_center()
                        .child(div().flex_1().min_w_0().child(self.render_tabs(window, cx)))
                        .child(self.render_modes(cx)),
                )
            })
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .children(editor)
                    .when(!has_tabs, |empty| empty.child(self.render_no_tabs(cx))),
            )
            .when(show_search, |center| {
                center.child(div().h(px(280.)).child(self.search.clone()))
            })
            .when(show_references, |center| {
                center.child(div().h(px(280.)).child(self.references.clone()))
            })
            .when(show_attribute, |center| {
                center.child(div().h(px(280.)).child(self.attribute.clone()))
            })
            .into_any_element();

        v_flex()
            .id("workspace")
            .key_context(WORKSPACE_CONTEXT)
            .track_focus(&self.focus_handle)
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(crate::image_paste::drags_from_outside_use_the_mouse())
            .on_action(
                cx.listener(|_, _: &crate::copying::CopyAsPlain, window, cx| {
                    crate::copying::nothing_selected(window, cx);
                }),
            )
            .on_action(
                cx.listener(|_, _: &crate::copying::CopyAsAsciiDoc, window, cx| {
                    crate::copying::nothing_selected(window, cx);
                }),
            )
            .on_action(
                cx.listener(|_, _: &crate::copying::CopyAsMarkdown, window, cx| {
                    crate::copying::nothing_selected(window, cx);
                }),
            )
            .on_action(
                cx.listener(|_, _: &crate::copying::CopyAsFormatted, window, cx| {
                    crate::copying::nothing_selected(window, cx);
                }),
            )
            .on_action(cx.listener(Self::on_open_folder))
            .on_action(cx.listener(Self::on_open_file))
            .on_action(cx.listener(Self::on_quick_open))
            .on_action(cx.listener(Self::on_open_recent))
            .on_action(cx.listener(Self::on_new_page))
            .on_action(cx.listener(Self::on_new_module))
            .on_action(cx.listener(Self::on_new_project))
            .on_action(cx.listener(Self::on_build_site))
            .on_action(cx.listener(Self::on_analyse_impact))
            .on_action(cx.listener(Self::on_inspect_impact))
            .on_action(cx.listener(Self::on_delete_file))
            .on_action(cx.listener(Self::on_undo_delete))
            .on_action(cx.listener(Self::on_restore_deleted_file))
            .on_action(cx.listener(Self::on_compare_revisions))
            .on_action(cx.listener(Self::on_save))
            .on_action(cx.listener(Self::on_save_all))
            .on_action(cx.listener(Self::on_reload))
            .on_action(cx.listener(Self::on_overwrite))
            .on_action(cx.listener(Self::on_close))
            .on_action(cx.listener(Self::on_close_others))
            .on_action(cx.listener(Self::on_close_left))
            .on_action(cx.listener(Self::on_close_right))
            .on_action(cx.listener(Self::on_close_clean))
            .on_action(cx.listener(Self::on_close_all))
            .on_action(cx.listener(Self::on_keep_open))
            .on_action(cx.listener(Self::on_pin_tab))
            .on_action(cx.listener(Self::on_unpin_tab))
            .on_action(cx.listener(Self::on_reload_image))
            .on_action(cx.listener(|this, _: &ZoomIn, window, cx| {
                this.zoom_active_image(Box::new(ZoomIn), window, cx);
            }))
            .on_action(cx.listener(|this, _: &ZoomOut, window, cx| {
                this.zoom_active_image(Box::new(ZoomOut), window, cx);
            }))
            .on_action(cx.listener(|this, _: &ActualSize, window, cx| {
                this.zoom_active_image(Box::new(ActualSize), window, cx);
            }))
            .on_action(cx.listener(|this, _: &FitToWindow, window, cx| {
                this.zoom_active_image(Box::new(FitToWindow), window, cx);
            }))
            .on_action(cx.listener(|this, _: &FitWidth, window, cx| {
                this.zoom_active_image(Box::new(FitWidth), window, cx);
            }))
            .on_action(cx.listener(Self::on_expand_sidebar))
            .on_action(cx.listener(Self::on_collapse_sidebar))
            .on_action(cx.listener(Self::on_collapse_sidebar_level))
            .on_action(cx.listener(Self::on_reset_sidebar))
            .on_action(cx.listener(Self::on_sidebar_menu))
            .on_action(cx.listener(Self::on_reveal_in_files))
            .on_action(cx.listener(Self::on_undo))
            .on_action(cx.listener(Self::on_redo))
            .on_action(cx.listener(Self::on_toggle_strong))
            .on_action(cx.listener(Self::on_toggle_emphasis))
            .on_action(cx.listener(Self::on_toggle_code))
            .on_action(cx.listener(Self::on_toggle_highlight))
            .on_action(cx.listener(Self::on_insert_table))
            .on_action(cx.listener(Self::on_insert_code_block))
            .on_action(cx.listener(Self::on_insert_admonition))
            .on_action(cx.listener(Self::on_insert_link))
            .on_action(cx.listener(Self::on_insert_image))
            .on_action(cx.listener(Self::on_follow_link))
            .on_action(cx.listener(Self::on_go_to_definition))
            .on_action(cx.listener(Self::on_go_back))
            .on_action(cx.listener(Self::on_go_forward))
            .on_action(cx.listener(Self::on_peek_include))
            .on_action(cx.listener(Self::on_find))
            .on_action(cx.listener(Self::on_replace))
            .on_action(cx.listener(Self::on_rename))
            .on_action(cx.listener(Self::on_find_references))
            .on_action(cx.listener(Self::on_inspect_attribute))
            .on_action(cx.listener(Self::on_go_to_symbol))
            .on_action(cx.listener(Self::on_go_to_symbol_in_page))
            .on_action(cx.listener(Self::on_rename_anchor))
            .on_action(cx.listener(Self::on_reindex))
            .on_action(cx.listener(Self::on_run_audit))
            .on_action(cx.listener(Self::on_refresh_git))
            .on_action(cx.listener(Self::on_revert_change))
            .on_action(cx.listener(Self::on_format_table))
            .on_action(cx.listener(Self::on_toggle_line_comment))
            .on_action(cx.listener(Self::on_next_change))
            .on_action(cx.listener(Self::on_previous_change))
            .on_action(cx.listener(Self::on_show_changes))
            .on_action(cx.listener(Self::on_show_graph))
            .on_action(cx.listener(Self::on_show_local_graph))
            .on_action(cx.listener(Self::on_reset_graph_layout))
            .on_action(cx.listener(Self::on_export_graph))
            .on_action(cx.listener(Self::on_open_in_version))
            .on_action(cx.listener(Self::on_toggle_blame))
            .on_action(cx.listener(Self::on_open_on_remote))
            .on_action(cx.listener(Self::on_copy_remote_link))
            .on_action(cx.listener(Self::on_stage_file))
            .on_action(cx.listener(Self::on_unstage_file))
            .on_action(cx.listener(Self::on_stage_all))
            .on_action(cx.listener(Self::on_commit_changes))
            .on_action(cx.listener(Self::on_push))
            .on_action(cx.listener(Self::on_export_page_pdf))
            .on_action(cx.listener(Self::on_export_page_html))
            .on_action(cx.listener(Self::on_export_component_pdf))
            .on_action(cx.listener(Self::on_export_pdf_profile))
            .on_action(cx.listener(Self::on_export_page_docx))
            .on_action(cx.listener(Self::on_export_component_docx))
            .on_action(cx.listener(Self::on_export_docx_profile))
            .on_action(cx.listener(Self::on_export_page_kindle))
            .on_action(cx.listener(Self::on_export_component_kindle))
            .on_action(cx.listener(Self::on_export_kindle_profile))
            .on_action(cx.listener(Self::on_export_page_epub))
            .on_action(cx.listener(Self::on_export_component_epub))
            .on_action(cx.listener(Self::on_export_epub_profile))
            .on_action(cx.listener(Self::on_export_page_docbook))
            .on_action(cx.listener(Self::on_export_component_docbook))
            .on_action(cx.listener(Self::on_export_docbook_profile))
            .on_action(cx.listener(Self::on_export_page_docx_themed))
            .on_action(cx.listener(Self::on_export_component_docx_themed))
            .on_action(cx.listener(Self::on_export_page_pdf_with_theme))
            .on_action(cx.listener(Self::on_save_and_commit))
            .on_action(cx.listener(Self::on_open_settings))
            .on_action(cx.listener(Self::on_open_settings_file))
            .on_action(cx.listener(Self::on_check_for_updates))
            .on_action(cx.listener(Self::on_show_diagnostics))
            .on_action(cx.listener(Self::on_show_documentation))
            .on_action(cx.listener(Self::on_show_about))
            .on_action(cx.listener(Self::on_share_workspace))
            .on_action(cx.listener(Self::on_join_session))
            .on_action(cx.listener(Self::on_copy_invitation))
            .on_action(cx.listener(Self::on_stop_sharing))
            .on_action(cx.listener(Self::on_leave_session))
            .on_action(cx.listener(Self::on_stop_following))
            .on_action(cx.listener(Self::on_add_comment))
            .on_action(cx.listener(Self::on_suggest_change))
            .on_action(cx.listener(Self::on_next_comment))
            .on_action(cx.listener(Self::on_previous_comment))
            .on_action(cx.listener(Self::on_recover_unsaved))
            .on_action(cx.listener(Self::on_local_history))
            .on_action(cx.listener(Self::on_reload_settings))
            .on_action(cx.listener(Self::on_toggle_theme))
            .on_action(cx.listener(Self::on_select_theme))
            .on_action(cx.listener(Self::on_select_font_set))
            .on_action(cx.listener(Self::on_select_authoring_profile))
            .on_action(cx.listener(Self::on_follow_system))
            .on_action(cx.listener(Self::on_light_appearance))
            .on_action(cx.listener(Self::on_dark_appearance))
            .on_action(cx.listener(Self::on_reload_themes))
            .on_action(cx.listener(Self::on_open_mirror))
            .on_action(cx.listener(Self::on_palette))
            .on_action(cx.listener(Self::on_toggle_preview))
            .on_action(cx.listener(Self::on_detach_preview))
            .on_action(cx.listener(Self::on_toggle_preview_sync))
            .on_action(cx.listener(Self::on_toggle_pdf_preview))
            .on_action(cx.listener(Self::on_toggle_pdf_window))
            .on_action(cx.listener(Self::on_zoom_in))
            .on_action(cx.listener(Self::on_zoom_out))
            .on_action(cx.listener(Self::on_actual_size))
            .on_action(cx.listener(Self::on_fit_to_window))
            .on_action(cx.listener(Self::on_fit_width))
            .on_action(cx.listener(Self::on_pin_preview))
            .on_action(cx.listener(Self::on_retry_diagrams))
            .on_action(cx.listener(Self::on_show_source))
            .on_action(cx.listener(Self::on_show_visual))
            .on_action(cx.listener(Self::on_show_split))
            .child(
                TitleBar::new().child(
                    h_flex()
                        .gap_1()
                        .child(self.app_menu.clone())
                        .child(
                            Button::new("back")
                                .ghost()
                                .xsmall()
                                .icon(IconName::ArrowLeft)
                                .tooltip("Go Back")
                                .disabled(!can_back)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.on_go_back(&GoBack, window, cx);
                                })),
                        )
                        .child(
                            Button::new("forward")
                                .ghost()
                                .xsmall()
                                .icon(IconName::ArrowRight)
                                .tooltip("Go Forward")
                                .disabled(!can_forward)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.on_go_forward(&GoForward, window, cx);
                                })),
                        )
                        .child(div().px_2().text_sm().child(title))
                        .child(
                            Button::new("palette")
                                .ghost()
                                .xsmall()
                                .label("Commands")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.on_palette(&CommandPalette, window, cx);
                                })),
                        )
                        .child(self.render_preview_toggles(layout, cx)),
                ),
            )
            .child(
                div().flex_1().min_h_0().child(
                    h_resizable("workspace-panels")
                        .child(
                            resizable_panel()
                                .size(px(280.))
                                .child(self.render_sidebar(cx)),
                        )
                        .child(
                            resizable_panel().child(match docked_preview {
                                Some(preview) => {
                                    h_resizable("editor-preview")
                                        .child(resizable_panel().child(center))
                                        .child(resizable_panel().size(px(520.)).child(
                                            preview.cached(
                                                gpui::StyleRefinement::default().size_full(),
                                            ),
                                        ))
                                        .into_any_element()
                                }
                                None => center,
                            }),
                        )
                        .child(
                            resizable_panel().size(px(240.)).child(
                                v_flex()
                                    .size_full()
                                    .bg(cx.theme().sidebar)
                                    .child(
                                        div()
                                            .px_2()
                                            .py_1()
                                            .text_xs()
                                            .text_color(cx.theme().muted_foreground)
                                            .child("Outline"),
                                    )
                                    .child(div().flex_1().min_h_0().child(self.render_tree(
                                        &self.outline.clone(),
                                        "outline",
                                        cx,
                                    ))),
                            ),
                        ),
                ),
            )
            .child(self.render_status(window, cx))
            // Painted last, so the typing benchmark knows when the frame's paint ended.
            .children(crate::typing_bench::paint_marker())
    }
}

/// What a sidebar row needs of its tree item, without the subtree a folder's item owns.
struct RowItem {
    id: SharedString,
    label: SharedString,
}

impl RowItem {
    fn of(item: &gpui_component::tree::TreeItem) -> Self {
        Self {
            id: item.id.clone(),
            label: item.label.clone(),
        }
    }
}

/// A selection the status bar counted the words of: the page, its version and the range.
type SelectionKey = (DocumentId, u64, usize, usize);

/// Runs `f` on the view once the window's first frame is on screen. A next-frame callback runs
/// as a frame begins, before it is presented, so the second runs after the first frame was.
/// GPUI's test platform draws no frames, so there `f` runs at the end of the effect cycle,
/// after the window's first draw.
fn after_first_frame(
    window: &mut Window,
    cx: &mut Context<WorkspaceView>,
    f: impl FnOnce(&mut WorkspaceView, &mut Window, &mut Context<WorkspaceView>) + 'static,
) {
    let view = cx.weak_entity();
    let run = move |window: &mut Window, cx: &mut App| {
        view.update(cx, |this, cx| f(this, window, cx)).ok();
    };
    if cfg!(test) {
        window.defer(cx, run);
    } else {
        window.on_next_frame(move |window, _| window.on_next_frame(run));
    }
}
