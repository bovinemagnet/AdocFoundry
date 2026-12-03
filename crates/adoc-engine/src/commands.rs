//! The built-in command set. Ids are stable: front ends, the CLI and future integrations bind to
//! them.

use crate::{
    command::FnCommand, engine::UndoMode, CommandArgs, CommandCategory, CommandContext, CommandId,
    CommandOutcome, CommandRegistry, CommandSpec, Engine, EngineError, TabItem, TextEdit,
};

/// Stable command ids.
pub mod ids {
    use crate::CommandId;

    pub const WORKSPACE_OPEN_FOLDER: CommandId = CommandId::new("workspace.open_folder");
    pub const WORKSPACE_REINDEX: CommandId = CommandId::new("workspace.reindex");
    pub const QUALITY_RUN_AUDIT: CommandId = CommandId::new("quality.run_audit");
    pub const WORKSPACE_QUICK_OPEN: CommandId = CommandId::new("workspace.quick_open");
    pub const WORKSPACE_OPEN_RECENT: CommandId = CommandId::new("workspace.open_recent");
    pub const DOCUMENT_OPEN: CommandId = CommandId::new("document.open");
    pub const DOCUMENT_BROWSE: CommandId = CommandId::new("document.browse");
    pub const DOCUMENT_KEEP_OPEN: CommandId = CommandId::new("document.keep_open");
    pub const DOCUMENT_PIN_TAB: CommandId = CommandId::new("document.pin_tab");
    pub const DOCUMENT_UNPIN_TAB: CommandId = CommandId::new("document.unpin_tab");
    pub const DOCUMENT_MOVE_TAB: CommandId = CommandId::new("document.move_tab");
    pub const IMAGE_RELOAD: CommandId = CommandId::new("image.reload");
    pub const SIDEBAR_EXPAND_ALL: CommandId = CommandId::new("sidebar.expand_all");
    pub const SIDEBAR_COLLAPSE_ALL: CommandId = CommandId::new("sidebar.collapse_all");
    pub const SIDEBAR_COLLAPSE_ONE_LEVEL: CommandId = CommandId::new("sidebar.collapse_one_level");
    pub const SIDEBAR_RESET_EXPANSION: CommandId = CommandId::new("sidebar.reset_expansion");
    pub const SIDEBAR_EXPAND_BELOW: CommandId = CommandId::new("sidebar.expand_below");
    pub const SIDEBAR_COLLAPSE_BELOW: CommandId = CommandId::new("sidebar.collapse_below");
    pub const DOCUMENT_SAVE: CommandId = CommandId::new("document.save");
    pub const DOCUMENT_SAVE_ALL: CommandId = CommandId::new("document.save_all");
    pub const DOCUMENT_OVERWRITE: CommandId = CommandId::new("document.overwrite");
    pub const DOCUMENT_RELOAD: CommandId = CommandId::new("document.reload");
    pub const DOCUMENT_CLOSE: CommandId = CommandId::new("document.close");
    pub const DOCUMENT_CLOSE_OTHERS: CommandId = CommandId::new("document.close_others");
    pub const DOCUMENT_CLOSE_LEFT: CommandId = CommandId::new("document.close_left");
    pub const DOCUMENT_CLOSE_RIGHT: CommandId = CommandId::new("document.close_right");
    pub const DOCUMENT_CLOSE_CLEAN: CommandId = CommandId::new("document.close_clean");
    pub const DOCUMENT_CLOSE_ALL: CommandId = CommandId::new("document.close_all");
    pub const DOCUMENT_RECOVER_UNSAVED: CommandId = CommandId::new("document.recover_unsaved");
    pub const DOCUMENT_RECOVER: CommandId = CommandId::new("document.recover");
    pub const DOCUMENT_DISCARD_RECOVERY: CommandId = CommandId::new("document.discard_recovery");
    pub const DOCUMENT_LOCAL_HISTORY: CommandId = CommandId::new("document.local_history");
    pub const DOCUMENT_RESTORE_VERSION: CommandId = CommandId::new("document.restore_version");
    pub const EDIT_INSERT_TEXT: CommandId = CommandId::new("edit.insert_text");
    pub const EDIT_REPLACE_RANGE: CommandId = CommandId::new("edit.replace_range");
    pub const EDIT_UNDO: CommandId = CommandId::new("edit.undo");
    pub const EDIT_REDO: CommandId = CommandId::new("edit.redo");
    pub const NAVIGATE_DEFINITION: CommandId = CommandId::new("navigate.definition");
    pub const NAVIGATE_FOLLOW_LINK: CommandId = CommandId::new("navigate.follow_link");
    pub const NAVIGATE_BACK: CommandId = CommandId::new("navigate.back");
    pub const NAVIGATE_FORWARD: CommandId = CommandId::new("navigate.forward");
    pub const NAVIGATE_PEEK_INCLUDE: CommandId = CommandId::new("navigate.peek_include");
    pub const NAVIGATE_FIND_REFERENCES: CommandId = CommandId::new("navigate.find_references");
    pub const NAVIGATE_INSPECT_ATTRIBUTE: CommandId = CommandId::new("navigate.inspect_attribute");
    pub const NAVIGATE_GO_TO_SYMBOL: CommandId = CommandId::new("navigate.go_to_symbol");
    pub const NAVIGATE_GO_TO_SYMBOL_IN_PAGE: CommandId =
        CommandId::new("navigate.go_to_symbol_in_page");
    pub const NAVIGATE_GO_TO: CommandId = CommandId::new("navigate.go_to");
    pub const NAVIGATE_REVEAL: CommandId = CommandId::new("navigate.reveal");
    pub const WORKSPACE_SEARCH: CommandId = CommandId::new("workspace.search");
    pub const WORKSPACE_REPLACE: CommandId = CommandId::new("workspace.replace");
    pub const WORKSPACE_APPLY_PREVIEW: CommandId = CommandId::new("workspace.apply_preview");
    pub const PAGE_RENAME: CommandId = CommandId::new("page.rename");
    pub const FILE_DELETE: CommandId = CommandId::new("file.delete");
    pub const FILE_UNDO_DELETE: CommandId = CommandId::new("file.undo_delete");
    pub const FILE_RESTORE_DELETED: CommandId = CommandId::new("file.restore_deleted");
    pub const PAGE_NEW: CommandId = CommandId::new("page.new");
    pub const PAGE_NEW_PARTIAL: CommandId = CommandId::new("page.new_partial");
    pub const FILE_NEW: CommandId = CommandId::new("file.new");
    pub const APPEARANCE_SAVE: CommandId = CommandId::new("appearance.save");
    pub const APPEARANCE_SAVE_FONT_SET: CommandId = CommandId::new("appearance.save_font_set");
    pub const NAV_ADD_PAGE: CommandId = CommandId::new("nav.add_page");
    pub const MODULE_NEW: CommandId = CommandId::new("module.new");
    pub const PROJECT_NEW: CommandId = CommandId::new("project.new");
    pub const PROJECT_BUILD_SITE: CommandId = CommandId::new("project.build_site");
    pub const IMPACT_ANALYSE_CHANGES: CommandId = CommandId::new("impact.analyse_changes");
    pub const IMPACT_COMPARE_REVISIONS: CommandId = CommandId::new("impact.compare_revisions");
    pub const IMPACT_INSPECT: CommandId = CommandId::new("impact.inspect");
    pub const ANCHOR_RENAME: CommandId = CommandId::new("anchor.rename");
    pub const SETTINGS_OPEN: CommandId = CommandId::new("settings.open");
    pub const APP_CHECK_FOR_UPDATES: CommandId = CommandId::new("app.check_for_updates");
    pub const APP_DIAGNOSTICS: CommandId = CommandId::new("app.diagnostics");
    pub const APP_ABOUT: CommandId = CommandId::new("app.about");
    pub const APP_DOCUMENTATION: CommandId = CommandId::new("app.documentation");
    pub const APP_QUIT: CommandId = CommandId::new("app.quit");
    pub const COLLAB_SHARE: CommandId = CommandId::new("collaboration.share_workspace");
    pub const COLLAB_JOIN: CommandId = CommandId::new("collaboration.join");
    pub const COLLAB_COPY_INVITATION: CommandId = CommandId::new("collaboration.copy_invitation");
    pub const COLLAB_STOP: CommandId = CommandId::new("collaboration.stop_sharing");
    pub const COLLAB_LEAVE: CommandId = CommandId::new("collaboration.leave");
    pub const COLLAB_ADMIT: CommandId = CommandId::new("collaboration.admit");
    pub const COLLAB_DENY: CommandId = CommandId::new("collaboration.deny");
    pub const COLLAB_GRANT_EDIT: CommandId = CommandId::new("collaboration.grant_edit");
    pub const COLLAB_REVOKE_EDIT: CommandId = CommandId::new("collaboration.revoke_edit");
    pub const COLLAB_REMOVE: CommandId = CommandId::new("collaboration.remove");
    pub const COLLAB_OPEN_FILE: CommandId = CommandId::new("collaboration.open_file");
    pub const COLLAB_FOLLOW: CommandId = CommandId::new("collaboration.follow");
    pub const COLLAB_STOP_FOLLOWING: CommandId = CommandId::new("collaboration.stop_following");
    pub const COMMENTS_ADD: CommandId = CommandId::new("comments.add");
    pub const COMMENTS_REPLY: CommandId = CommandId::new("comments.reply");
    pub const COMMENTS_RESOLVE: CommandId = CommandId::new("comments.resolve");
    pub const COMMENTS_REOPEN: CommandId = CommandId::new("comments.reopen");
    pub const COMMENTS_EDIT: CommandId = CommandId::new("comments.edit");
    pub const COMMENTS_DELETE: CommandId = CommandId::new("comments.delete");
    pub const COMMENTS_NEXT: CommandId = CommandId::new("comments.next");
    pub const COMMENTS_PREVIOUS: CommandId = CommandId::new("comments.previous");
    pub const COMMENTS_SUGGEST: CommandId = CommandId::new("comments.suggest");
    pub const COMMENTS_ACCEPT: CommandId = CommandId::new("comments.accept");
    pub const COMMENTS_REJECT: CommandId = CommandId::new("comments.reject");
    pub const SETTINGS_OPEN_FILE: CommandId = CommandId::new("settings.open_file");
    pub const SETTINGS_SAVE: CommandId = CommandId::new("settings.save");
    pub const SETTINGS_RELOAD: CommandId = CommandId::new("settings.reload");
    pub const VIEW_TOGGLE_PREVIEW: CommandId = CommandId::new("view.toggle_preview");
    pub const VIEW_DETACH_PREVIEW: CommandId = CommandId::new("view.detach_preview");
    pub const VIEW_TOGGLE_SCROLL_SYNC: CommandId = CommandId::new("view.toggle_scroll_sync");
    pub const VIEW_TOGGLE_PDF_PREVIEW: CommandId = CommandId::new("view.toggle_pdf_preview");
    pub const VIEW_TOGGLE_PDF_WINDOW: CommandId = CommandId::new("view.toggle_pdf_window");
    pub const PREVIEW_PIN: CommandId = CommandId::new("preview.pin");
    pub const PREVIEW_AUTHORING_PROFILE: CommandId = CommandId::new("preview.authoring_profile");
    pub const PREVIEW_RETRY_DIAGRAMS: CommandId = CommandId::new("preview.retry_diagrams");
    pub const VIEW_SHOW_SOURCE: CommandId = CommandId::new("view.show_source");
    pub const VIEW_SHOW_VISUAL: CommandId = CommandId::new("view.show_visual");
    pub const VIEW_SHOW_SPLIT: CommandId = CommandId::new("view.show_split");
    pub const VIEW_GRAPH: CommandId = CommandId::new("view.graph");
    pub const VIEW_LOCAL_GRAPH: CommandId = CommandId::new("view.local_graph");
    pub const GRAPH_RESET_LAYOUT: CommandId = CommandId::new("graph.reset_layout");
    pub const GRAPH_EXPORT: CommandId = CommandId::new("graph.export");
    pub const VISUAL_INSERT_TEXT: CommandId = CommandId::new("visual.insert_text");
    pub const VISUAL_DELETE_BACKWARD: CommandId = CommandId::new("visual.delete_backward");
    pub const VISUAL_DELETE_FORWARD: CommandId = CommandId::new("visual.delete_forward");
    pub const EDIT_TOGGLE_STRONG: CommandId = CommandId::new("edit.toggle_strong");
    pub const EDIT_TOGGLE_EMPHASIS: CommandId = CommandId::new("edit.toggle_emphasis");
    pub const EDIT_TOGGLE_CODE: CommandId = CommandId::new("edit.toggle_code");
    pub const EDIT_TOGGLE_HIGHLIGHT: CommandId = CommandId::new("edit.toggle_highlight");
    pub const EDIT_INSERT_LINK: CommandId = CommandId::new("edit.insert_link");
    pub const EDIT_REMOVE_LINK: CommandId = CommandId::new("edit.remove_link");
    pub const VISUAL_SPLIT_BLOCK: CommandId = CommandId::new("visual.split_block");
    pub const VISUAL_INSERT_BLOCK: CommandId = CommandId::new("visual.insert_block");
    pub const EDIT_SET_BLOCK_TYPE: CommandId = CommandId::new("edit.set_block_type");
    pub const EDIT_TOGGLE_BULLET_LIST: CommandId = CommandId::new("edit.toggle_bullet_list");
    pub const EDIT_TOGGLE_NUMBERED_LIST: CommandId = CommandId::new("edit.toggle_numbered_list");
    pub const EDIT_TOGGLE_CHECKLIST: CommandId = CommandId::new("edit.toggle_checklist");
    pub const EDIT_TOGGLE_CHECKED: CommandId = CommandId::new("edit.toggle_checked");
    pub const EDIT_INDENT_LIST_ITEM: CommandId = CommandId::new("edit.indent_list_item");
    pub const EDIT_OUTDENT_LIST_ITEM: CommandId = CommandId::new("edit.outdent_list_item");
    pub const EDIT_INSERT_CODE_BLOCK: CommandId = CommandId::new("edit.insert_code_block");
    pub const EDIT_INSERT_ADMONITION: CommandId = CommandId::new("edit.insert_admonition");
    pub const EDIT_INSERT_TABLE: CommandId = CommandId::new("edit.insert_table");
    pub const EDIT_INSERT_TABLE_ROW: CommandId = CommandId::new("edit.insert_table_row");
    pub const EDIT_DELETE_TABLE_ROW: CommandId = CommandId::new("edit.delete_table_row");
    pub const EDIT_INSERT_TABLE_COLUMN: CommandId = CommandId::new("edit.insert_table_column");
    pub const EDIT_DELETE_TABLE_COLUMN: CommandId = CommandId::new("edit.delete_table_column");
    pub const EDIT_FORMAT_TABLE: CommandId = CommandId::new("edit.format_table");
    pub const EDIT_COPY_PLAIN: CommandId = CommandId::new("edit.copy_plain");
    pub const EDIT_COPY_ASCIIDOC: CommandId = CommandId::new("edit.copy_asciidoc");
    pub const EDIT_COPY_MARKDOWN: CommandId = CommandId::new("edit.copy_markdown");
    pub const EDIT_COPY_FORMATTED: CommandId = CommandId::new("edit.copy_formatted");
    pub const EDIT_TOGGLE_LINE_COMMENT: CommandId = CommandId::new("edit.toggle_line_comment");
    pub const EDIT_INSERT_IMAGE: CommandId = CommandId::new("edit.insert_image");
    pub const EDIT_EDIT_IMAGE: CommandId = CommandId::new("edit.edit_image");
    pub const EDIT_PLACE_IMAGES: CommandId = CommandId::new("edit.place_images");
    pub const GIT_REFRESH: CommandId = CommandId::new("git.refresh");
    pub const GIT_REVERT_HUNK: CommandId = CommandId::new("git.revert_hunk");
    pub const GIT_NEXT_CHANGE: CommandId = CommandId::new("git.next_change");
    pub const GIT_PREVIOUS_CHANGE: CommandId = CommandId::new("git.previous_change");
    pub const GIT_SHOW_CHANGES: CommandId = CommandId::new("git.show_changes");
    pub const NAVIGATE_OPEN_IN_VERSION: CommandId = CommandId::new("navigate.open_in_version");
    pub const GIT_SHOW_BLAME: CommandId = CommandId::new("git.show_blame");
    pub const NAVIGATE_OPEN_ON_REMOTE: CommandId = CommandId::new("navigate.open_on_remote");
    pub const NAVIGATE_COPY_REMOTE_LINK: CommandId = CommandId::new("navigate.copy_remote_link");
    pub const GIT_STAGE: CommandId = CommandId::new("git.stage");
    pub const GIT_UNSTAGE: CommandId = CommandId::new("git.unstage");
    pub const GIT_STAGE_ALL_ADOC: CommandId = CommandId::new("git.stage_all_adoc");
    pub const GIT_COMMIT: CommandId = CommandId::new("git.commit");
    pub const GIT_PUSH: CommandId = CommandId::new("git.push");
    pub const GIT_SAVE_AND_COMMIT: CommandId = CommandId::new("git.save_and_commit");
    pub const EXPORT_PDF_PAGE: CommandId = CommandId::new("export.pdf_page");
    pub const EXPORT_PDF_COMPONENT: CommandId = CommandId::new("export.pdf_component");
    pub const EXPORT_PDF_PROFILE: CommandId = CommandId::new("export.pdf_profile");
    pub const EXPORT_PDF_PAGES: CommandId = CommandId::new("export.pdf_pages");
    pub const EXPORT_DOCX_PAGE: CommandId = CommandId::new("export.docx_page");
    pub const EXPORT_DOCX_COMPONENT: CommandId = CommandId::new("export.docx_component");
    pub const EXPORT_DOCX_PROFILE: CommandId = CommandId::new("export.docx_profile");
    pub const EXPORT_DOCX_PAGE_THEMED: CommandId = CommandId::new("export.docx_page_themed");
    pub const EXPORT_DOCX_COMPONENT_THEMED: CommandId =
        CommandId::new("export.docx_component_themed");
    pub const EXPORT_KINDLE_PAGE: CommandId = CommandId::new("export.kindle_page");
    pub const EXPORT_KINDLE_COMPONENT: CommandId = CommandId::new("export.kindle_component");
    pub const EXPORT_KINDLE_PROFILE: CommandId = CommandId::new("export.kindle_profile");
    pub const EXPORT_EPUB_PAGE: CommandId = CommandId::new("export.epub_page");
    pub const EXPORT_EPUB_COMPONENT: CommandId = CommandId::new("export.epub_component");
    pub const EXPORT_DOCBOOK_PAGE: CommandId = CommandId::new("export.docbook_page");
    pub const EXPORT_DOCBOOK_COMPONENT: CommandId = CommandId::new("export.docbook_component");
    pub const EXPORT_DOCBOOK_PROFILE: CommandId = CommandId::new("export.docbook_profile");
    pub const EXPORT_EPUB_PROFILE: CommandId = CommandId::new("export.epub_profile");
    pub const EXPORT_HTML_PAGE: CommandId = CommandId::new("export.html_page");
    pub const SPELLING_ADD_TO_WORKSPACE: CommandId = CommandId::new("spelling.add_to_workspace");
    pub const SPELLING_ADD_TO_USER: CommandId = CommandId::new("spelling.add_to_user");
}

type Run = fn(&mut Engine, CommandArgs) -> Result<CommandOutcome, EngineError>;

pub(crate) const fn spec(
    id: CommandId,
    title: &'static str,
    category: CommandCategory,
    default_binding: Option<&'static str>,
    when: CommandContext,
) -> CommandSpec {
    CommandSpec {
        id,
        title,
        category,
        default_binding,
        when,
    }
}

pub(crate) fn register_builtin(registry: &mut CommandRegistry) {
    use CommandCategory::{Document, Edit, Help, Navigate, View, Workspace};
    use CommandContext::{ActiveDocument, ActiveTab, Always};

    let builtin: [(CommandSpec, Run); 44] = [
        (
            spec(
                ids::WORKSPACE_SEARCH,
                "Find in Workspace",
                Workspace,
                Some("cmd-shift-f"),
                Always,
            ),
            workspace_search,
        ),
        (
            spec(
                ids::WORKSPACE_REPLACE,
                "Replace in Workspace",
                Workspace,
                Some("cmd-shift-h"),
                Always,
            ),
            workspace_replace,
        ),
        (
            spec(
                ids::WORKSPACE_APPLY_PREVIEW,
                "Apply Preview",
                Workspace,
                None,
                Always,
            ),
            workspace_apply_preview,
        ),
        (
            spec(
                ids::PAGE_RENAME,
                "Rename Page",
                Workspace,
                Some("f2"),
                ActiveDocument,
            ),
            page_rename,
        ),
        (
            spec(
                ids::ANCHOR_RENAME,
                "Rename Anchor",
                Workspace,
                None,
                ActiveDocument,
            ),
            anchor_rename,
        ),
        (
            spec(
                ids::NAVIGATE_FOLLOW_LINK,
                "Follow Link",
                Navigate,
                Some("cmd-enter"),
                ActiveDocument,
            ),
            navigate_follow_link,
        ),
        (
            spec(
                ids::NAVIGATE_BACK,
                "Go Back",
                Navigate,
                Some("ctrl--"),
                Always,
            ),
            navigate_back,
        ),
        (
            spec(
                ids::NAVIGATE_FORWARD,
                "Go Forward",
                Navigate,
                Some("ctrl-shift--"),
                Always,
            ),
            navigate_forward,
        ),
        (
            spec(
                ids::NAVIGATE_PEEK_INCLUDE,
                "Peek Include",
                Navigate,
                Some("alt-f12"),
                ActiveDocument,
            ),
            navigate_peek_include,
        ),
        (
            spec(
                ids::NAVIGATE_FIND_REFERENCES,
                "Find References",
                Navigate,
                Some("alt-shift-f12"),
                ActiveDocument,
            ),
            navigate_find_references,
        ),
        (
            spec(
                ids::NAVIGATE_INSPECT_ATTRIBUTE,
                "Inspect Attribute",
                Navigate,
                None,
                ActiveDocument,
            ),
            navigate_inspect_attribute,
        ),
        (
            spec(
                ids::NAVIGATE_GO_TO_SYMBOL,
                "Go to Symbol in Workspace",
                Navigate,
                Some("cmd-t"),
                Always,
            ),
            |engine, args| navigate_symbols(engine, args, ids::NAVIGATE_GO_TO_SYMBOL),
        ),
        (
            spec(
                ids::NAVIGATE_GO_TO_SYMBOL_IN_PAGE,
                "Go to Symbol in Page",
                Navigate,
                Some("cmd-r"),
                ActiveDocument,
            ),
            |engine, args| navigate_symbols(engine, args, ids::NAVIGATE_GO_TO_SYMBOL_IN_PAGE),
        ),
        (
            spec(
                ids::NAVIGATE_DEFINITION,
                "Go to Definition",
                Navigate,
                Some("f12"),
                ActiveDocument,
            ),
            navigate_definition,
        ),
        (
            spec(
                ids::WORKSPACE_OPEN_FOLDER,
                "Open Folder",
                Workspace,
                Some("cmd-shift-o"),
                Always,
            ),
            workspace_open_folder,
        ),
        (
            spec(
                ids::WORKSPACE_REINDEX,
                "Re-index Workspace",
                Workspace,
                None,
                Always,
            ),
            workspace_reindex,
        ),
        (
            spec(
                ids::QUALITY_RUN_AUDIT,
                "Run Quality Audit",
                Workspace,
                None,
                Always,
            ),
            quality_run_audit,
        ),
        (
            spec(
                ids::SETTINGS_OPEN,
                "Open Settings",
                View,
                Some("cmd-,"),
                Always,
            ),
            // The front end shows them.
            |_, _| Ok(CommandOutcome::Done),
        ),
        (
            spec(
                ids::SETTINGS_OPEN_FILE,
                "Open Settings File",
                View,
                None,
                Always,
            ),
            settings_open_file,
        ),
        (
            spec(ids::APP_QUIT, "Quit", Workspace, Some("cmd-q"), Always),
            |_, _| Ok(CommandOutcome::Quit),
        ),
        (
            spec(
                ids::APP_CHECK_FOR_UPDATES,
                "Check for Updates",
                Help,
                None,
                Always,
            ),
            check_for_updates,
        ),
        (
            spec(
                ids::DOCUMENT_OPEN,
                "Open File",
                Document,
                Some("cmd-o"),
                Always,
            ),
            document_open,
        ),
        (
            spec(
                ids::DOCUMENT_SAVE,
                "Save",
                Document,
                Some("cmd-s"),
                ActiveDocument,
            ),
            document_save,
        ),
        (
            spec(
                ids::DOCUMENT_SAVE_ALL,
                "Save All",
                Document,
                Some("cmd-alt-s"),
                Always,
            ),
            document_save_all,
        ),
        (
            spec(
                ids::DOCUMENT_OVERWRITE,
                "Save, Overwriting the File on Disk",
                Document,
                None,
                ActiveDocument,
            ),
            document_overwrite,
        ),
        (
            spec(
                ids::DOCUMENT_RELOAD,
                "Reload from Disk",
                Document,
                None,
                ActiveDocument,
            ),
            document_reload,
        ),
        (
            spec(
                ids::DOCUMENT_CLOSE,
                "Close",
                Document,
                Some("cmd-w"),
                ActiveTab,
            ),
            document_close,
        ),
        // Tab order is the engine's (`tab_order`), as the app shows it, and these leave pinned
        // tabs open; the keys are Zed's, but for Close All, whose `cmd-k w` is Show Visual here.
        (
            spec(
                ids::DOCUMENT_CLOSE_OTHERS,
                "Close Others",
                Document,
                Some("cmd-alt-t"),
                ActiveTab,
            ),
            |engine, args| document_close_many(engine, ids::DOCUMENT_CLOSE_OTHERS, args),
        ),
        (
            spec(
                ids::DOCUMENT_CLOSE_LEFT,
                "Close Left",
                Document,
                Some("cmd-k e"),
                ActiveTab,
            ),
            |engine, args| document_close_many(engine, ids::DOCUMENT_CLOSE_LEFT, args),
        ),
        (
            spec(
                ids::DOCUMENT_CLOSE_RIGHT,
                "Close Right",
                Document,
                Some("cmd-k t"),
                ActiveTab,
            ),
            |engine, args| document_close_many(engine, ids::DOCUMENT_CLOSE_RIGHT, args),
        ),
        (
            spec(
                ids::DOCUMENT_CLOSE_CLEAN,
                "Close Clean",
                Document,
                Some("cmd-k u"),
                ActiveTab,
            ),
            |engine, args| document_close_many(engine, ids::DOCUMENT_CLOSE_CLEAN, args),
        ),
        (
            spec(
                ids::DOCUMENT_CLOSE_ALL,
                "Close All",
                Document,
                Some("cmd-k cmd-w"),
                ActiveTab,
            ),
            |engine, args| document_close_many(engine, ids::DOCUMENT_CLOSE_ALL, args),
        ),
        (
            spec(
                ids::EDIT_INSERT_TEXT,
                "Insert Text",
                Edit,
                None,
                ActiveDocument,
            ),
            edit_insert_text,
        ),
        (
            spec(
                ids::EDIT_REPLACE_RANGE,
                "Replace Range",
                Edit,
                None,
                ActiveDocument,
            ),
            edit_replace_range,
        ),
        (
            spec(ids::EDIT_UNDO, "Undo", Edit, Some("cmd-z"), ActiveDocument),
            edit_undo,
        ),
        (
            spec(
                ids::EDIT_REDO,
                "Redo",
                Edit,
                Some("cmd-shift-z"),
                ActiveDocument,
            ),
            edit_redo,
        ),
        (
            spec(ids::SETTINGS_RELOAD, "Reload Settings", View, None, Always),
            settings_reload,
        ),
        (
            spec(
                ids::VIEW_TOGGLE_PREVIEW,
                "Toggle Preview",
                View,
                Some("cmd-k v"),
                Always,
            ),
            view_toggle_preview,
        ),
        (
            spec(
                ids::VIEW_DETACH_PREVIEW,
                "Detach Preview",
                View,
                None,
                Always,
            ),
            view_detach_preview,
        ),
        (
            spec(
                ids::VIEW_TOGGLE_SCROLL_SYNC,
                "Toggle Preview Scroll Sync",
                View,
                None,
                Always,
            ),
            view_toggle_scroll_sync,
        ),
        (
            spec(ids::PREVIEW_PIN, "Pin Preview", View, None, Always),
            preview_pin,
        ),
        (
            spec(
                ids::PREVIEW_RETRY_DIAGRAMS,
                "Retry Failed Diagrams",
                View,
                None,
                Always,
            ),
            preview_retry_diagrams,
        ),
        (
            spec(
                ids::NAVIGATE_GO_TO,
                "Go to Location",
                Navigate,
                None,
                Always,
            ),
            navigate_go_to,
        ),
        (
            spec(
                ids::NAVIGATE_REVEAL,
                "Reveal in Editor",
                Navigate,
                None,
                Always,
            ),
            navigate_reveal,
        ),
    ];
    for (spec, run) in builtin {
        register(registry, spec, run);
    }
    crate::visual::register_visual(registry);
    crate::copy::register_copy(registry);
    crate::tabs::register_tabs(registry);
    crate::images::register_images(registry);
    crate::place_images::register_place_images(registry);
    crate::doctor::register_doctor(registry);
    crate::about::register_about(registry);
    crate::format_table::register_format_table(registry);
    crate::line_comment::register_line_comment(registry);
    crate::html_export::register_html_export(registry);
    crate::spelling::register_spelling(registry);
    crate::recovery::register_recovery(registry);
    crate::local_history::register_local_history(registry);
    crate::expansion::register_expansion(registry);
    crate::quick_open::register_quick_open(registry);
    crate::session::register_session(registry);
    crate::new_page::register_new_page(registry);
    crate::new_module::register_new_module(registry);
    crate::new_project::register_new_project(registry);
    crate::site_build::register_site_build(registry);
    crate::impact_inspection::register_impact_inspection(registry);
    crate::deletion::register_deletion(registry);
    crate::comments::register_comments(registry);
    crate::appearance::register_appearance(registry);
    crate::setting_specs::register_setting_specs(registry);
    #[cfg(feature = "collab")]
    crate::collab_session::register_collaboration(registry);
    crate::font_sets::register_font_sets(registry);
    crate::authoring::register_authoring(registry);
    crate::graph::register_graph(registry);
    #[cfg(feature = "git")]
    {
        crate::git::register_git(registry);
        crate::versions::register_versions(registry);
        crate::commit::register_commit(registry);
    }
    #[cfg(feature = "export")]
    crate::export::register_export(registry);
}

pub(crate) fn register(registry: &mut CommandRegistry, spec: CommandSpec, run: Run) {
    registry
        .register(Box::new(FnCommand { spec, run }))
        .expect("built-in command ids are unique");
}

fn invalid(command: CommandId, expected: &'static str) -> EngineError {
    EngineError::InvalidArguments { command, expected }
}

fn document_open(engine: &mut Engine, args: CommandArgs) -> Result<CommandOutcome, EngineError> {
    let CommandArgs::Path(path) = args else {
        return Err(invalid(ids::DOCUMENT_OPEN, "a path"));
    };
    engine
        .open_item(&path, crate::OpenDisposition::Persistent)
        .map(CommandOutcome::opened)
}

fn document_save(engine: &mut Engine, args: CommandArgs) -> Result<CommandOutcome, EngineError> {
    let CommandArgs::Document(id) = args else {
        return Err(invalid(ids::DOCUMENT_SAVE, "a document"));
    };
    // A guest's Save asks the host, the only one who writes the file.
    #[cfg(feature = "collab")]
    if engine.is_shared_guest(id) {
        return engine.request_shared_save(id).map(|_| CommandOutcome::Done);
    }
    engine.save(id).map(|()| CommandOutcome::Done)
}

fn document_overwrite(
    engine: &mut Engine,
    args: CommandArgs,
) -> Result<CommandOutcome, EngineError> {
    let CommandArgs::Document(id) = args else {
        return Err(invalid(ids::DOCUMENT_OVERWRITE, "a document"));
    };
    engine.overwrite(id).map(|()| CommandOutcome::Done)
}

fn document_reload(engine: &mut Engine, args: CommandArgs) -> Result<CommandOutcome, EngineError> {
    let CommandArgs::Document(id) = args else {
        return Err(invalid(ids::DOCUMENT_RELOAD, "a document"));
    };
    engine.reload(id).map(|()| CommandOutcome::Done)
}

fn document_save_all(engine: &mut Engine, _: CommandArgs) -> Result<CommandOutcome, EngineError> {
    let dirty: Vec<_> = engine
        .documents()
        .filter(|document| document.dirty && !document.untitled)
        .map(|document| document.id)
        .collect();
    // A file changed outside is left for the user to decide about, and one that cannot be
    // written is reported; every other page is saved all the same.
    let mut failed: Vec<EngineError> = dirty
        .into_iter()
        .filter_map(|id| engine.save(id).err())
        .collect();
    // A conflict is returned before any other failure, for the front end to ask about; the
    // others are reported as the command's failures.
    let Some(first) = failed
        .iter()
        .position(|error| matches!(error, EngineError::SaveConflict { .. }))
        .or((!failed.is_empty()).then_some(0))
    else {
        return Ok(CommandOutcome::Done);
    };
    let returned = failed.remove(first);
    for error in failed {
        engine.emit(crate::EngineEvent::CommandFailed {
            command: ids::DOCUMENT_SAVE_ALL,
            error: error.to_string(),
        });
    }
    Err(returned)
}

fn document_close(engine: &mut Engine, args: CommandArgs) -> Result<CommandOutcome, EngineError> {
    let item = match args {
        CommandArgs::Document(id) => TabItem::Document(id),
        CommandArgs::Image(id) => TabItem::Image(id),
        _ => return Err(invalid(ids::DOCUMENT_CLOSE, "a document or image")),
    };
    engine.close_item(item).map(|()| CommandOutcome::Done)
}

/// Close Others, Left, Right, Clean and All, around the tab of `CommandArgs::Document` or
/// `CommandArgs::Image` (Clean and All need none), discarding unsaved edits as Close does. The
/// tab acted on stays active when the active one closes.
fn document_close_many(
    engine: &mut Engine,
    command: CommandId,
    args: CommandArgs,
) -> Result<CommandOutcome, EngineError> {
    let id = match args {
        CommandArgs::Document(id) => {
            if engine.document(id).is_none() {
                return Err(EngineError::UnknownDocument(id));
            }
            Some(TabItem::Document(id))
        }
        CommandArgs::Image(id) => {
            if engine.image(id).is_none() {
                return Err(EngineError::NotFound(format!(
                    "image {} is not open",
                    id.get()
                )));
            }
            Some(TabItem::Image(id))
        }
        CommandArgs::None
            if matches!(command, ids::DOCUMENT_CLOSE_CLEAN | ids::DOCUMENT_CLOSE_ALL) =>
        {
            None
        }
        _ => return Err(invalid(command, "a document or image")),
    };
    let closing = match id {
        Some(id) => engine.closed_by(command, id),
        None => engine.closed_by_any(command),
    };
    let active = engine.active_item();
    for closed in closing.iter().copied() {
        engine.close_item(closed)?;
    }
    if let (Some(id), Some(active)) = (id, active) {
        if closing.contains(&active) && engine.tab_order().contains(&id) {
            engine.activate(id);
        }
    }
    Ok(CommandOutcome::Done)
}

fn edit_insert_text(engine: &mut Engine, args: CommandArgs) -> Result<CommandOutcome, EngineError> {
    let CommandArgs::Text { id, range, text } = args else {
        return Err(invalid(ids::EDIT_INSERT_TEXT, "a document, range and text"));
    };
    let single_character = range.is_empty() && text.chars().count() == 1;
    let mode = if single_character {
        UndoMode::Typing
    } else {
        UndoMode::Group(engine.new_group())
    };
    engine.apply_edits(id, vec![TextEdit::new(range, text)], mode)?;
    Ok(CommandOutcome::Done)
}

fn edit_replace_range(
    engine: &mut Engine,
    args: CommandArgs,
) -> Result<CommandOutcome, EngineError> {
    let CommandArgs::Text { id, range, text } = args else {
        return Err(invalid(
            ids::EDIT_REPLACE_RANGE,
            "a document, range and text",
        ));
    };
    let group = engine.new_group();
    engine.apply_edits(id, vec![TextEdit::new(range, text)], UndoMode::Group(group))?;
    Ok(CommandOutcome::Done)
}

fn edit_undo(engine: &mut Engine, args: CommandArgs) -> Result<CommandOutcome, EngineError> {
    let CommandArgs::Document(id) = args else {
        return Err(invalid(ids::EDIT_UNDO, "a document"));
    };
    engine
        .document(id)
        .ok_or(EngineError::UnknownDocument(id))?;
    if let Some(group) = engine.undo_stack(id).and_then(|stack| stack.top_group()) {
        engine.check_group(group, false)?;
    }
    engine.undo(id);
    Ok(CommandOutcome::Done)
}

fn edit_redo(engine: &mut Engine, args: CommandArgs) -> Result<CommandOutcome, EngineError> {
    let CommandArgs::Document(id) = args else {
        return Err(invalid(ids::EDIT_REDO, "a document"));
    };
    engine
        .document(id)
        .ok_or(EngineError::UnknownDocument(id))?;
    if let Some(group) = engine.undo_stack(id).and_then(|stack| stack.redo_group()) {
        engine.check_group(group, true)?;
    }
    engine.redo(id);
    Ok(CommandOutcome::Done)
}

fn settings_reload(engine: &mut Engine, _: CommandArgs) -> Result<CommandOutcome, EngineError> {
    engine.reload_settings().map(|()| CommandOutcome::Done)
}

fn workspace_open_folder(
    engine: &mut Engine,
    args: CommandArgs,
) -> Result<CommandOutcome, EngineError> {
    let CommandArgs::Path(path) = args else {
        return Err(invalid(ids::WORKSPACE_OPEN_FOLDER, "a path"));
    };
    engine
        .open_workspace(vec![path])
        .map(|()| CommandOutcome::Done)
}

/// Shows or hides the preview. The PDF is a way of showing an open preview, so hiding it turns
/// the PDF off, back where the preview was before the PDF, and it opens again as the rendered
/// page (#420).
fn view_toggle_preview(engine: &mut Engine, _: CommandArgs) -> Result<CommandOutcome, EngineError> {
    let mut layout = engine.preview_layout();
    if layout.visible && layout.pdf {
        layout.hide_pdf();
        layout.visible = false;
    } else {
        layout.visible = !layout.visible;
    }
    engine.set_preview_layout(layout);
    Ok(CommandOutcome::Done)
}

/// Moves the preview into its own window, or back beside the editor.
fn view_detach_preview(engine: &mut Engine, _: CommandArgs) -> Result<CommandOutcome, EngineError> {
    let mut layout = engine.preview_layout();
    layout.detached = !layout.detached || !layout.visible;
    layout.visible = true;
    engine.set_preview_layout(layout);
    Ok(CommandOutcome::Done)
}

fn view_toggle_scroll_sync(
    engine: &mut Engine,
    _: CommandArgs,
) -> Result<CommandOutcome, EngineError> {
    let mut layout = engine.preview_layout();
    layout.scroll_sync = !layout.scroll_sync;
    engine.set_preview_layout(layout);
    Ok(CommandOutcome::Done)
}

/// Pins the preview to the given document, or the active one; unpins when already pinned.
fn preview_pin(engine: &mut Engine, args: CommandArgs) -> Result<CommandOutcome, EngineError> {
    let mut layout = engine.preview_layout();
    if layout.pinned.is_some() {
        layout.pinned = None;
    } else {
        let id = match args {
            CommandArgs::Document(id) => id,
            _ => engine
                .active()
                .ok_or_else(|| EngineError::NotFound("no document to pin".to_owned()))?,
        };
        if engine.document(id).is_none() {
            return Err(EngineError::UnknownDocument(id));
        }
        layout.pinned = Some(id);
        layout.visible = true;
    }
    engine.set_preview_layout(layout);
    Ok(CommandOutcome::Done)
}

/// Renders again the diagrams that failed, looking for their tools again (#429).
fn preview_retry_diagrams(
    engine: &mut Engine,
    _: CommandArgs,
) -> Result<CommandOutcome, EngineError> {
    engine.retry_diagrams();
    Ok(CommandOutcome::Done)
}

fn workspace_reindex(engine: &mut Engine, _: CommandArgs) -> Result<CommandOutcome, EngineError> {
    engine.reindex();
    Ok(CommandOutcome::Done)
}

fn quality_run_audit(engine: &mut Engine, _: CommandArgs) -> Result<CommandOutcome, EngineError> {
    engine.run_audit();
    Ok(CommandOutcome::Done)
}

/// Returns the user settings file, creating an empty one so it can be opened for editing.
/// The app reads the feed: the engine makes no request.
fn check_for_updates(_: &mut Engine, _: CommandArgs) -> Result<CommandOutcome, EngineError> {
    Ok(CommandOutcome::CheckForUpdates(
        crate::updates::FEED.to_owned(),
    ))
}

fn settings_open_file(engine: &mut Engine, _: CommandArgs) -> Result<CommandOutcome, EngineError> {
    let path = engine
        .settings()
        .user_file()
        .map(std::path::Path::to_path_buf)
        .or_else(crate::Settings::default_user_file)
        .ok_or_else(|| EngineError::NotFound("no configuration directory".to_owned()))?;
    if !path.exists() {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| EngineError::io(parent, error))?;
        }
        std::fs::write(&path, "").map_err(|error| EngineError::io(&path, error))?;
    }
    Ok(CommandOutcome::External(path))
}

fn navigate_definition(
    engine: &mut Engine,
    args: CommandArgs,
) -> Result<CommandOutcome, EngineError> {
    let CommandArgs::Offset { id, offset } = args else {
        return Err(invalid(ids::NAVIGATE_DEFINITION, "a document and offset"));
    };
    engine
        .document(id)
        .ok_or(EngineError::UnknownDocument(id))?;
    match engine.definition(id, offset) {
        Some(crate::DefinitionTarget::Location(location)) => Ok(CommandOutcome::Location(location)),
        Some(crate::DefinitionTarget::External(path)) => Ok(CommandOutcome::External(path)),
        None => Err(EngineError::NotFound(format!(
            "nothing to follow at offset {offset}"
        ))),
    }
}

/// The references to the anchor at the offset, or else to the page.
fn navigate_find_references(
    engine: &mut Engine,
    args: CommandArgs,
) -> Result<CommandOutcome, EngineError> {
    let CommandArgs::Offset { id, offset } = args else {
        return Err(invalid(
            ids::NAVIGATE_FIND_REFERENCES,
            "a document and offset",
        ));
    };
    engine
        .document(id)
        .ok_or(EngineError::UnknownDocument(id))?;
    Ok(CommandOutcome::References(
        engine.reference_matches(id, offset),
    ))
}

/// Where the value of the attribute at the offset comes from.
fn navigate_inspect_attribute(
    engine: &mut Engine,
    args: CommandArgs,
) -> Result<CommandOutcome, EngineError> {
    let CommandArgs::Offset { id, offset } = args else {
        return Err(invalid(
            ids::NAVIGATE_INSPECT_ATTRIBUTE,
            "a document and offset",
        ));
    };
    engine
        .document(id)
        .ok_or(EngineError::UnknownDocument(id))?;
    Ok(CommandOutcome::Attribute(
        engine.inspect_attribute(id, offset).map(Box::new),
    ))
}

/// The sections, anchors and page titles matching the query: in the workspace, or with
/// `navigate.go_to_symbol_in_page` in the given document. Going to one is `navigate.go_to`.
fn navigate_symbols(
    engine: &mut Engine,
    args: CommandArgs,
    command: CommandId,
) -> Result<CommandOutcome, EngineError> {
    let CommandArgs::Query { query, document } = args else {
        return Err(invalid(command, "a query"));
    };
    let page = match (command == ids::NAVIGATE_GO_TO_SYMBOL_IN_PAGE, document) {
        (false, _) => None,
        (true, Some(id)) => {
            engine
                .document(id)
                .ok_or(EngineError::UnknownDocument(id))?;
            Some(id)
        }
        (true, None) => return Err(invalid(command, "a query and a document")),
    };
    Ok(CommandOutcome::Symbols(engine.symbols(&query, page)))
}

fn navigate_follow_link(
    engine: &mut Engine,
    args: CommandArgs,
) -> Result<CommandOutcome, EngineError> {
    let CommandArgs::Offset { id, offset } = args else {
        return Err(invalid(ids::NAVIGATE_FOLLOW_LINK, "a document and offset"));
    };
    engine.follow_link(id, offset)
}

/// Opens a location, keeping where the user was in the back history: a link in the preview.
fn navigate_go_to(engine: &mut Engine, args: CommandArgs) -> Result<CommandOutcome, EngineError> {
    let CommandArgs::Position(position) = args else {
        return Err(invalid(ids::NAVIGATE_GO_TO, "a position"));
    };
    engine.go_to(position, true)
}

/// Opens a location without recording history: the source of a block clicked in the preview.
fn navigate_reveal(engine: &mut Engine, args: CommandArgs) -> Result<CommandOutcome, EngineError> {
    let CommandArgs::Position(position) = args else {
        return Err(invalid(ids::NAVIGATE_REVEAL, "a position"));
    };
    engine.go_to(position, false)
}

fn navigate_back(engine: &mut Engine, _: CommandArgs) -> Result<CommandOutcome, EngineError> {
    engine.go_back()
}

fn navigate_forward(engine: &mut Engine, _: CommandArgs) -> Result<CommandOutcome, EngineError> {
    engine.go_forward()
}

fn navigate_peek_include(
    engine: &mut Engine,
    args: CommandArgs,
) -> Result<CommandOutcome, EngineError> {
    let CommandArgs::Offset { id, offset } = args else {
        return Err(invalid(ids::NAVIGATE_PEEK_INCLUDE, "a document and offset"));
    };
    engine.peek_include(id, offset)
}

fn workspace_search(engine: &mut Engine, args: CommandArgs) -> Result<CommandOutcome, EngineError> {
    let CommandArgs::Search(request) = args else {
        return Err(invalid(ids::WORKSPACE_SEARCH, "a search request"));
    };
    engine.search(request).map(|_| CommandOutcome::Done)
}

#[derive(serde::Deserialize)]
struct ReplaceArgs {
    request: crate::SearchRequest,
    replacement: String,
    /// Only these matches; every match when absent.
    matches: Option<Vec<SelectedMatch>>,
}

#[derive(serde::Deserialize)]
struct SelectedMatch {
    path: std::path::PathBuf,
    start: usize,
    end: usize,
}

/// `Custom { request, replacement, matches? }` → a preview to apply with
/// `workspace.apply_preview`.
fn workspace_replace(
    engine: &mut Engine,
    args: CommandArgs,
) -> Result<CommandOutcome, EngineError> {
    const EXPECTED: &str = "`{ request, replacement, matches? }`";
    let CommandArgs::Custom(value) = args else {
        return Err(invalid(ids::WORKSPACE_REPLACE, EXPECTED));
    };
    let args: ReplaceArgs =
        serde_json::from_value(value).map_err(|_| invalid(ids::WORKSPACE_REPLACE, EXPECTED))?;
    let selected: Option<Vec<_>> = args.matches.map(|matches| {
        matches
            .into_iter()
            .map(|selected| {
                (
                    selected.path,
                    adoc_core::SourceRange::new(selected.start, selected.end),
                )
            })
            .collect()
    });
    engine
        .replace_preview(&args.request, &args.replacement, selected.as_deref())
        .map(CommandOutcome::Preview)
}

/// `Custom { preview_id }`.
fn workspace_apply_preview(
    engine: &mut Engine,
    args: CommandArgs,
) -> Result<CommandOutcome, EngineError> {
    let id = match args {
        CommandArgs::Custom(value) => value.get("preview_id").and_then(serde_json::Value::as_u64),
        _ => None,
    }
    .ok_or_else(|| invalid(ids::WORKSPACE_APPLY_PREVIEW, "`{ preview_id }`"))?;
    engine
        .apply_preview(crate::PreviewId::from_raw(id))
        .map(|_| CommandOutcome::Done)
}

/// Previews renaming the anchor at the caret (`range.start`) to `text`.
fn anchor_rename(engine: &mut Engine, args: CommandArgs) -> Result<CommandOutcome, EngineError> {
    let CommandArgs::Text { id, range, text } = args else {
        return Err(invalid(ids::ANCHOR_RENAME, "a document, offset and new id"));
    };
    engine
        .anchor_rename_preview(id, range.start, text.trim())
        .map(CommandOutcome::Preview)
}

fn page_rename(engine: &mut Engine, args: CommandArgs) -> Result<CommandOutcome, EngineError> {
    let CommandArgs::Rename { id, new_path } = args else {
        return Err(invalid(ids::PAGE_RENAME, "a document and new path"));
    };
    engine
        .rename_preview(id, &new_path)
        .map(CommandOutcome::Preview)
}
