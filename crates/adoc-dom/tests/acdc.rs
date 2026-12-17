//! The acdc-parser implementation over the render fixture corpus.

use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    sync::Arc,
};

use adoc_dom::{
    AcdcParser, Block, BlockKind, DocumentParser, Dom, IncludeResolver, Inline, ListKind,
    NoIncludes, ParseInput,
};

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/render")
        .join(name)
}

fn parse_fixture(name: &str) -> adoc_dom::Dom {
    let path = fixture(name);
    let text = std::fs::read_to_string(&path).unwrap();
    AcdcParser.parse(&ParseInput::new(&path, &text))
}

#[test]
fn parses_every_block_kind() {
    let dom = parse_fixture("blocks.adoc");
    let kinds: BTreeSet<&str> = dom.walk().iter().map(|block| block.kind_name()).collect();
    for expected in [
        "section",
        "heading",
        "paragraph",
        "unordered-list",
        "ordered-list",
        "checklist",
        "description-list",
        "callout-list",
        "admonition",
        "listing",
        "literal",
        "quote",
        "verse",
        "sidebar",
        "example",
        "open",
        "table",
        "image",
        "diagram",
        "stem",
        "passthrough",
        "thematic-break",
        "page-break",
    ] {
        assert!(kinds.contains(expected), "no {expected} block in {kinds:?}");
    }
    assert!(!kinds.contains("unsupported"), "{kinds:?}");
    assert_eq!(
        dom.title.as_deref().map(Inline::plain_text).as_deref(),
        Some("Every Block Kind")
    );

    let (language, text, callouts) = dom
        .walk()
        .into_iter()
        .find_map(|block| match &block.kind {
            BlockKind::Listing {
                language,
                text,
                callouts,
            } => Some((language.clone(), text.clone(), callouts.clone())),
            _ => None,
        })
        .unwrap();
    assert_eq!(language.as_deref(), Some("rust"));
    assert!(text.contains("println!(\"hi\");"));
    assert!(!text.contains("<1>"));
    assert!(
        text.contains("println!(\"hi\");\n"),
        "the comment before a callout goes with it, as in Asciidoctor: {text:?}"
    );
    assert_eq!(callouts.len(), 1);
    assert_eq!(callouts[0].line, 1);

    let (kind, source) = dom
        .walk()
        .into_iter()
        .find_map(|block| match &block.kind {
            BlockKind::Diagram { kind, source } => Some((kind.clone(), source.clone())),
            _ => None,
        })
        .unwrap();
    assert_eq!(kind, "mermaid");
    assert!(source.contains("A --> B"));

    let checklist = dom
        .walk()
        .into_iter()
        .find_map(|block| match &block.kind {
            BlockKind::List {
                kind: ListKind::Checklist,
                items,
            } => Some(items.clone()),
            _ => None,
        })
        .unwrap();
    let checked: Vec<_> = checklist.iter().map(|item| item.checked).collect();
    assert_eq!(checked, [Some(true), Some(false)]);
}

#[test]
fn inline_formatting_and_references_are_kept() {
    let dom = parse_fixture("blocks.adoc");
    let paragraph = dom
        .walk()
        .into_iter()
        .find_map(|block| match &block.kind {
            BlockKind::Paragraph { inlines }
                if Inline::plain_text(inlines).starts_with("A paragraph") =>
            {
                Some(inlines.clone())
            }
            _ => None,
        })
        .unwrap();
    let has = |test: &dyn Fn(&Inline) -> bool| paragraph.iter().any(test);
    assert!(has(&|inline| matches!(inline, Inline::Bold(_))));
    assert!(has(&|inline| matches!(inline, Inline::Italic(_))));
    assert!(has(&|inline| matches!(inline, Inline::Monospace(_))));
    assert!(has(&|inline| matches!(inline, Inline::Highlight(_))));
    assert!(has(
        &|inline| matches!(inline, Inline::Span { roles, .. } if roles == &["underline"])
    ));
    assert!(has(
        &|inline| matches!(inline, Inline::Xref { target, .. } if target == "other.adoc#details")
    ));
    assert!(has(
        &|inline| matches!(inline, Inline::Link { target, .. } if target == "https://example.com")
    ));
    assert!(has(&|inline| matches!(
        inline,
        Inline::Footnote { number: 1, .. }
    )));
    assert!(
        Inline::plain_text(&paragraph).contains("about Foundry"),
        "attributes are substituted: {}",
        Inline::plain_text(&paragraph)
    );
}

#[test]
fn spans_map_through_includes() {
    let dom = parse_fixture("blocks.adoc");
    let from_partial: Vec<_> = dom
        .walk()
        .into_iter()
        .filter(|block| block.meta.span.path.ends_with("partials/included.adoc"))
        .collect();
    assert_eq!(
        from_partial.len(),
        2,
        "a paragraph and a list come from the partial"
    );
    let list = from_partial
        .iter()
        .find(|block| block.kind_name() == "unordered-list")
        .unwrap();
    assert_eq!(list.meta.span.line, 3);
    assert_eq!(list.meta.span.include_chain, ["partials/included.adoc"]);
    let partial = std::fs::read_to_string(fixture("partials/included.adoc")).unwrap();
    let range = list.meta.span.range;
    assert!(partial[range.start..range.end].starts_with("* An item"));

    // Page content keeps the page's own path and lines.
    let first = &dom.blocks[0];
    assert!(first.meta.span.path.ends_with("render/blocks.adoc"));
    assert!(first.meta.span.include_chain.is_empty());
}

struct Antora;

impl IncludeResolver for Antora {
    fn read(&self, requested: &Path) -> Option<(PathBuf, String)> {
        requested
            .file_name()?
            .to_str()?
            .strip_prefix("partial$")
            .map(|name| {
                (
                    PathBuf::from(format!("/component/partials/{name}")),
                    "Shared text.\n".to_owned(),
                )
            })
    }
}

#[test]
fn antora_attributes_apply() {
    let path = Path::new("/component/pages/index.adoc");
    let text = "= Page\n\nThis is {page-component-name} {page-component-version}.\n\ninclude::partial$shared.adoc[]\n";
    let dom = AcdcParser.parse(&ParseInput {
        path,
        text,
        attributes: vec![
            ("page-component-name".to_owned(), "demo".to_owned()),
            ("page-component-version".to_owned(), "2.0".to_owned()),
        ],
        includes: Arc::new(Antora),
    });
    let texts: Vec<String> = dom
        .walk()
        .into_iter()
        .filter_map(|block| match &block.kind {
            BlockKind::Paragraph { inlines } => Some(Inline::plain_text(inlines)),
            _ => None,
        })
        .collect();
    assert_eq!(texts, ["This is demo 2.0.", "Shared text."]);
    let shared = dom.walk().into_iter().last().unwrap();
    assert_eq!(
        shared.meta.span.path,
        Path::new("/component/partials/shared.adoc")
    );
    assert_eq!(
        dom.attributes
            .get("page-component-name")
            .map(String::as_str),
        Some("demo")
    );
}

#[test]
fn half_typed_input_does_not_panic() {
    for text in [
        "",
        "=",
        "= ",
        "== Title\n----\nunterminated",
        "|===\n|a |b",
        "* [",
        "[source,\n----",
        "xref:",
        "include::[]",
        "image::[",
        "footnote:[",
        "<<",
        "[[",
        "....\n",
        "++++",
        ":attr",
        "* item\n** nested\n*** deeper\n.",
        "[cols=\"1,\n|===",
        "NOTE:",
        "[mermaid]\n----",
        "\u{feff}= Bom\n",
        "= T\n\nä ö ü 日本 🎉\n",
    ] {
        let dom = AcdcParser.parse(&ParseInput {
            path: Path::new("/draft.adoc"),
            text,
            attributes: Vec::new(),
            includes: Arc::new(NoIncludes),
        });
        let _ = dom.walk();
    }
}

#[test]
fn unsupported_constructs_are_kept() {
    // Nothing the author wrote is silently dropped: an unknown block macro and an unresolved
    // include both leave something visible behind.
    let text = "= Page\n\ncustom::target[option]\n\ninclude::missing.adoc[]\n";
    let dom = AcdcParser.parse(&ParseInput {
        path: Path::new("/page.adoc"),
        text,
        attributes: Vec::new(),
        includes: Arc::new(NoIncludes),
    });
    let all = dom
        .walk()
        .into_iter()
        .map(|block| match &block.kind {
            BlockKind::Paragraph { inlines } => Inline::plain_text(inlines),
            BlockKind::Unsupported { source, .. } => source.clone(),
            _ => String::new(),
        })
        .collect::<Vec<_>>()
        .join("\n");
    assert!(all.contains("custom::target"), "{all:?}");
    assert!(
        all.contains("missing.adoc") || !dom.warnings.is_empty(),
        "{all:?} {:?}",
        dom.warnings
    );
}

#[test]
fn ifeval_arithmetic_is_evaluated() {
    let text = "= Page\n:count: 2\n\nifeval::[{count} + 1 == 3]\nShown.\nendif::[]\n\nifeval::[{count} * 2 > 10]\nHidden.\nendif::[]\n";
    let dom = AcdcParser.parse(&ParseInput {
        path: Path::new("/page.adoc"),
        text,
        attributes: Vec::new(),
        includes: Arc::new(NoIncludes),
    });
    let texts: Vec<String> = dom
        .walk()
        .into_iter()
        .filter_map(|block| match &block.kind {
            BlockKind::Paragraph { inlines } => Some(Inline::plain_text(inlines)),
            _ => None,
        })
        .collect();
    assert_eq!(texts, ["Shown."]);
}

#[test]
fn a_block_s_subs_is_one_of_its_attributes() {
    // acdc reads `subs` into the block's substitutions rather than its attributes.
    let text = "[source,text,subs=attributes]\n----\nA\n----\n\n[subs=\"+quotes,-callouts\"]\n....\nB\n....\n\n[subs=none]\nC\n\n----\nD\n----\n";
    let dom = AcdcParser.parse(&ParseInput::new(Path::new("/page.adoc"), text));
    let subs: Vec<Option<&str>> = dom
        .blocks
        .iter()
        .map(|block| block.meta.attributes.get("subs").map(String::as_str))
        .collect();
    assert_eq!(
        subs,
        [
            Some("attributes"),
            Some("+quotes,-callouts"),
            Some("none"),
            None
        ]
    );
}

#[test]
fn spans_cover_the_whole_block() {
    // Location ends are exclusive byte offsets, including after a multi-byte character.
    let text = "= Page\n:toc:\n\nSome text.\n\nEnds in é\n\n|===\n|1 |22\n|===\n";
    let dom = AcdcParser.parse(&ParseInput::new(Path::new("/page.adoc"), text));
    let spans: Vec<&str> = dom
        .walk()
        .into_iter()
        .filter(|block| block.kind_name() == "paragraph")
        .map(|block| &text[block.meta.span.range.start..block.meta.span.range.end])
        .collect();
    assert_eq!(spans, ["Some text.", "Ends in é", "1", "22"]);
    assert_eq!(dom.attributes.get("toc").map(String::as_str), Some(""));

    let dom = parse_fixture("blocks.adoc");
    let partial = std::fs::read_to_string(fixture("partials/included.adoc")).unwrap();
    let paragraph = dom
        .walk()
        .into_iter()
        .find(|block| block.meta.span.path.ends_with("partials/included.adoc"))
        .unwrap();
    let range = paragraph.meta.span.range;
    assert_eq!(
        &partial[range.start..range.end],
        "A paragraph from a partial."
    );
}

#[test]
fn antora_image_targets_are_block_images() {
    // acdc does not accept `:` or `$` in a block image target; Antora ids need both.
    let text = "= Page\n\nimage::ROOT:image$architecture.svg[Architecture,200,100]\n\nimage::partial$x.png[]\n\nNot image::a:b.png[] an image.\n";
    let dom = AcdcParser.parse(&ParseInput::new(Path::new("/page.adoc"), text));
    let images: Vec<_> = dom
        .walk()
        .into_iter()
        .filter_map(|block| match &block.kind {
            BlockKind::Image {
                target,
                alt,
                width,
                height,
            } => Some((
                target.clone(),
                alt.clone(),
                width.clone(),
                height.clone(),
                block.meta.span.range,
            )),
            _ => None,
        })
        .collect();
    assert_eq!(images.len(), 2, "{images:?}");
    assert_eq!(images[0].0, "ROOT:image$architecture.svg");
    assert_eq!(images[0].1, "Architecture");
    assert_eq!(images[0].2.as_deref(), Some("200"));
    assert_eq!(images[0].3.as_deref(), Some("100"));
    assert!(text[images[0].4.start..images[0].4.end].starts_with("image::ROOT:"));
    assert_eq!(images[1].0, "partial$x.png");
    assert_eq!(images[1].1, "");
}

#[test]
fn inline_images_keep_alt_and_antora_targets() {
    let text =
        "Icons image:ROOT:icon.svg[Icon] and image:a$b.png[] and image:plain.png[Plain,16] here.\n";
    let dom = AcdcParser.parse(&ParseInput::new(Path::new("/page.adoc"), text));
    let BlockKind::Paragraph { inlines } = &dom.blocks[0].kind else {
        panic!("{:?}", dom.blocks[0].kind);
    };
    let images: Vec<(&str, &str)> = inlines
        .iter()
        .filter_map(|inline| match inline {
            Inline::Image { target, alt } => Some((target.as_str(), alt.as_str())),
            _ => None,
        })
        .collect();
    assert_eq!(
        images,
        [
            ("ROOT:icon.svg", "Icon"),
            ("a$b.png", ""),
            ("plain.png", "Plain")
        ]
    );
    assert_eq!(
        Inline::plain_text(inlines),
        "Icons Icon and  and Plain here."
    );
}

/// A macro written as passthrough text (`+image:ROOT:x.svg[]+`), as a page documenting the
/// syntax does, is text, not an image to find.
#[test]
fn an_inline_image_in_passthrough_text_stays_text() {
    let text =
        "Inline (`+image:ROOT:x.svg[]+`) and +image:a$b.png[]+ and image:ROOT:real.svg[Real].\n";
    let dom = AcdcParser.parse(&ParseInput::new(Path::new("/page.adoc"), text));
    let BlockKind::Paragraph { inlines } = &dom.blocks[0].kind else {
        panic!("{:?}", dom.blocks[0].kind);
    };
    let images: Vec<&str> = inlines
        .iter()
        .filter_map(|inline| match inline {
            Inline::Image { target, .. } => Some(target.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(images, ["ROOT:real.svg"]);
    assert_eq!(
        Inline::plain_text(inlines),
        "Inline (image:ROOT:x.svg[]) and image:a$b.png[] and Real."
    );
}

/// The same in a table cell, where this repository's implementation notes write it.
#[test]
fn an_inline_image_in_passthrough_text_in_a_cell_stays_text() {
    let text = "[cols=\"1,1\"]\n|===\n|acdc image targets\n|block (`+image::ROOT:image$x.svg[]+`) and inline (`+image:ROOT:x.svg[]+`) images\n|===\n";
    let dom = AcdcParser.parse(&ParseInput::new(Path::new("/page.adoc"), text));
    let debug = format!("{:?}", dom.blocks);
    assert!(!debug.contains("Image {"), "{debug}");
    assert!(debug.contains("image:ROOT:x.svg[]"), "{debug}");
}

#[test]
fn replacements_apply_outside_verbatim_content() {
    let text = "Copyright (C) -- it's done...\n\n[source]\n----\na -> b ... (C)\n----\n\n[literal]\nx -> y\n\nkeep \\(C) and +(R)+\n";
    let dom = AcdcParser.parse(&ParseInput::new(Path::new("/page.adoc"), text));
    let blocks = dom.walk();
    let BlockKind::Paragraph { inlines } = &blocks[0].kind else {
        panic!("{:?}", blocks[0].kind);
    };
    assert_eq!(
        Inline::plain_text(inlines),
        "Copyright \u{a9}\u{2009}\u{2014}\u{2009}it\u{2019}s done\u{2026}\u{200b}"
    );
    assert!(blocks.iter().any(|block| matches!(
        &block.kind,
        BlockKind::Listing { text, .. } if text == "a -> b ... (C)"
    )));
    assert!(blocks.iter().any(|block| matches!(
        &block.kind,
        BlockKind::Literal { text } if text == "x -> y"
    )));
    let last = blocks
        .iter()
        .rev()
        .find_map(|block| match &block.kind {
            BlockKind::Paragraph { inlines } => Some(Inline::plain_text(inlines)),
            _ => None,
        })
        .unwrap();
    assert_eq!(
        last, "keep (C) and (R)",
        "escaped and passed-through text is kept"
    );
}

/// Records what it is asked for and answers only the exact path a relative page implies.
struct Expects(std::sync::Mutex<Vec<PathBuf>>);

impl IncludeResolver for Expects {
    fn read(&self, requested: &Path) -> Option<(PathBuf, String)> {
        self.0.lock().unwrap().push(requested.to_path_buf());
        (requested == Path::new("docs/pages/example$diagram.mmd")).then(|| {
            (
                PathBuf::from("docs/examples/diagram.mmd"),
                "graph TD\n  A --> B\n".to_owned(),
            )
        })
    }
}

#[test]
fn includes_are_requested_beside_a_relative_page() {
    // A page given by a relative path asks for its includes relative to it too, as the
    // workspace's include map is keyed, even inside a verbatim block.
    let text = "= Page\n\n[mermaid]\n----\ninclude::example$diagram.mmd[]\n----\n";
    let expects = Arc::new(Expects(std::sync::Mutex::default()));
    let dom = AcdcParser.parse(&ParseInput {
        path: Path::new("docs/pages/page.adoc"),
        text,
        attributes: Vec::new(),
        includes: expects.clone(),
    });
    let requested = expects.0.lock().unwrap().clone();
    assert_eq!(requested, [PathBuf::from("docs/pages/example$diagram.mmd")]);
    assert!(dom.walk().iter().any(|block| matches!(
        &block.kind,
        BlockKind::Diagram { source, .. } if source.contains("A --> B")
    )));
}

struct Qualified;

impl IncludeResolver for Qualified {
    fn read(&self, requested: &Path) -> Option<(PathBuf, String)> {
        let name = requested.file_name()?.to_str()?;
        match name {
            "developer:example$flow.mmd" => Some((
                PathBuf::from("/c/modules/developer/examples/flow.mmd"),
                "graph TD\n  A --> B\n".to_owned(),
            )),
            "partial$outer.adoc" => Some((
                PathBuf::from("/c/modules/ROOT/partials/outer.adoc"),
                "Outer.\n\ninclude::other:partial$inner.adoc[]\n".to_owned(),
            )),
            "other:partial$inner.adoc" => Some((
                PathBuf::from("/c/modules/other/partials/inner.adoc"),
                "Inner.\n".to_owned(),
            )),
            _ => None,
        }
    }
}

#[test]
fn qualified_resource_ids_are_includes_not_uris() {
    // `module:family$path` looks like a URI scheme to a stock processor; Antora reads it as a
    // resource id, and so must we, in the page and in the files it includes.
    let text = "= Page\n\n[mermaid]\n----\ninclude::developer:example$flow.mmd[]\n----\n\ninclude::partial$outer.adoc[]\n\nAfter.\n";
    let dom = AcdcParser.parse(&ParseInput {
        path: Path::new("/c/modules/ROOT/pages/page.adoc"),
        text,
        attributes: Vec::new(),
        includes: Arc::new(Qualified),
    });
    let blocks = dom.walk();
    assert!(blocks.iter().any(|block| matches!(
        &block.kind,
        BlockKind::Diagram { source, .. } if source.contains("A --> B")
    )));
    let paragraphs: Vec<String> = blocks
        .iter()
        .filter_map(|block| match &block.kind {
            BlockKind::Paragraph { inlines } => Some(Inline::plain_text(inlines)),
            _ => None,
        })
        .collect();
    assert_eq!(paragraphs, ["Outer.", "Inner.", "After."]);
    let after = blocks.last().unwrap();
    assert_eq!(
        &text[after.meta.span.range.start..after.meta.span.range.end],
        "After."
    );
}

struct Beside(PathBuf);

impl IncludeResolver for Beside {
    fn read(&self, requested: &Path) -> Option<(PathBuf, String)> {
        (requested == self.0).then(|| (self.0.clone(), "Shared.\n".to_owned()))
    }
}

#[test]
fn includes_resolve_beside_a_page_above_the_working_directory() {
    let text = "= Page\n\ninclude::partial$shared.adoc[]\n";
    let dom = AcdcParser.parse(&ParseInput {
        path: Path::new("../elsewhere/pages/page.adoc"),
        text,
        attributes: Vec::new(),
        includes: Arc::new(Beside(PathBuf::from(
            "../elsewhere/pages/partial$shared.adoc",
        ))),
    });
    let texts: Vec<String> = dom
        .walk()
        .into_iter()
        .filter_map(|block| match &block.kind {
            BlockKind::Paragraph { inlines } => Some(Inline::plain_text(inlines)),
            _ => None,
        })
        .collect();
    assert_eq!(texts, ["Shared."]);
}

#[test]
fn document_title_keeps_its_subtitle() {
    // acdc splits `Main: Sub` into a title and a subtitle; the doctitle is the whole text.
    let text = "= Project Guide: Data Architecture Overview\n\nBody.\n";
    let dom = AcdcParser.parse(&ParseInput::new(Path::new("/page.adoc"), text));
    let title = dom.title.as_deref().map(Inline::plain_text);
    assert_eq!(
        title.as_deref(),
        Some("Project Guide: Data Architecture Overview")
    );
}

#[test]
fn line_comments_are_not_paragraph_text() {
    // A tag directive on a paragraph's last line is a comment, as anywhere else in it.
    let text = "= Page\n\n// tag::lead[]\n[.lead]\nThe *lead*.\n// end::lead[]\n\nMiddle\n// tag::x[]\nline.\n// end::x[]\n// another\n\nKept /// not a comment\n";
    let dom = AcdcParser.parse(&ParseInput::new(Path::new("/page.adoc"), text));
    let texts: Vec<String> = dom
        .walk()
        .into_iter()
        .filter_map(|block| match &block.kind {
            BlockKind::Paragraph { inlines } => Some(Inline::plain_text(inlines)),
            _ => None,
        })
        .collect();
    assert_eq!(
        texts,
        ["The lead.", "Middle\nline.", "Kept /// not a comment"]
    );
}

struct Tagged;

impl IncludeResolver for Tagged {
    fn read(&self, requested: &Path) -> Option<(PathBuf, String)> {
        requested.ends_with("tagged.adoc").then(|| {
            (
                PathBuf::from("/tagged.adoc"),
                "== Heading\n\n// tag::a[]\nTagged text.\n// end::a[]\n".to_owned(),
            )
        })
    }
}

#[test]
fn include_attributes_may_have_spaces() {
    // Asciidoctor reads `[tag=a, leveloffset=+1]`; acdc only reads it without the space.
    let text = "= Page\n\ninclude::tagged.adoc[tag=a, leveloffset=+1]\n\nAfter.\n";
    let dom = AcdcParser.parse(&ParseInput {
        path: Path::new("/page.adoc"),
        text,
        attributes: Vec::new(),
        includes: Arc::new(Tagged),
    });
    assert!(dom.warnings.is_empty(), "{:?}", dom.warnings);
    let texts: Vec<String> = dom
        .walk()
        .into_iter()
        .filter_map(|block| match &block.kind {
            BlockKind::Paragraph { inlines } => Some(Inline::plain_text(inlines)),
            _ => None,
        })
        .collect();
    assert_eq!(texts, ["Tagged text.", "After."]);
    let tagged = dom
        .walk()
        .into_iter()
        .find(|block| block.kind_name() == "paragraph")
        .unwrap();
    assert_eq!(tagged.meta.span.path, Path::new("/tagged.adoc"));
    // The page's own spans are unchanged.
    let after = dom.walk().into_iter().last().unwrap();
    let range = after.meta.span.range;
    assert_eq!(&text[range.start..range.end], "After.");
}

#[test]
fn unknown_include_attributes_are_ignored() {
    // Asciidoctor ignores attributes an include does not use; acdc rejects them.
    let text =
        "= Page\n\ninclude::tagged.adoc[tag=a,subs=\"attributes+\", leveloffset=+1]\n\nAfter.\n";
    let dom = AcdcParser.parse(&ParseInput {
        path: Path::new("/page.adoc"),
        text,
        attributes: Vec::new(),
        includes: Arc::new(Tagged),
    });
    assert!(dom.warnings.is_empty(), "{:?}", dom.warnings);
    let texts: Vec<String> = dom
        .walk()
        .into_iter()
        .filter_map(|block| match &block.kind {
            BlockKind::Paragraph { inlines } => Some(Inline::plain_text(inlines)),
            _ => None,
        })
        .collect();
    assert_eq!(texts, ["Tagged text.", "After."]);
    let after = dom.walk().into_iter().last().unwrap();
    assert_eq!(
        &text[after.meta.span.range.start..after.meta.span.range.end],
        "After."
    );
}

#[test]
fn tabbed_section_titles_parse() {
    // A tab between a title's `=` and its text is a separator, as a space is; inside a listing
    // it is kept as written.
    let text =
        "= Page\n\n== One\n\n=== Two\n\n====\tDeep\n\n===\tBack\n\n----\n==\tnot a title\n----\n";
    let dom = AcdcParser.parse(&ParseInput::new(Path::new("/page.adoc"), text));
    assert!(dom.warnings.is_empty(), "{:?}", dom.warnings);
    let titles: Vec<String> = dom
        .walk()
        .into_iter()
        .filter_map(|block| match &block.kind {
            BlockKind::Section { title, .. } => Some(Inline::plain_text(title)),
            _ => None,
        })
        .collect();
    assert_eq!(titles, ["One", "Two", "Deep", "Back"]);
    let listing = dom
        .walk()
        .into_iter()
        .find_map(|block| match &block.kind {
            BlockKind::Listing { text, .. } => Some(text.clone()),
            _ => None,
        })
        .unwrap();
    assert_eq!(listing, "==\tnot a title");
}

struct Partial;

impl IncludeResolver for Partial {
    fn read(&self, requested: &Path) -> Option<(PathBuf, String)> {
        requested.ends_with("partial.adoc").then(|| {
            (
                PathBuf::from("/partial.adoc"),
                "// tag::a[]\n----\ncode\n// tag::b[]\nmore\n// end::b[]\n----\n// end::a[]\n"
                    .to_owned(),
            )
        })
    }
}

fn listings(dom: &adoc_dom::Dom) -> Vec<String> {
    dom.walk()
        .into_iter()
        .filter_map(|block| match &block.kind {
            BlockKind::Listing { text, .. } => Some(text.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn tagged_includes_drop_other_tag_directives() {
    // As Asciidoctor: including by tag drops every tag directive line; a whole file keeps them.
    let text = "= Page\n\ninclude::partial.adoc[tag=a]\n\ninclude::partial.adoc[]\n";
    let dom = AcdcParser.parse(&ParseInput {
        path: Path::new("/page.adoc"),
        text,
        attributes: Vec::new(),
        includes: Arc::new(Partial),
    });
    assert_eq!(
        listings(&dom),
        ["code\nmore", "code\n// tag::b[]\nmore\n// end::b[]"]
    );
}

/// A file with two tagged regions, as an API schema keeps its parts.
struct Schema;

impl IncludeResolver for Schema {
    fn read(&self, requested: &Path) -> Option<(PathBuf, String)> {
        requested.ends_with("schema.adoc").then(|| {
            (
                PathBuf::from("/schema.adoc"),
                "// tag::intro-x[]\nIntro text.\n\n// end::intro-x[]\n// tag::other[]\nOther text.\n// end::other[]\n"
                    .to_owned(),
            )
        })
    }
}

#[test]
fn attributes_in_include_tags_are_substituted() {
    // As Asciidoctor, which substitutes attributes in the whole include line, not only its
    // target. Each include keeps its tags in the chain, so consecutive ones stay apart.
    let text = "= Page\n:q: x\n\ninclude::schema.adoc[tag=intro-{q}]\n\ninclude::schema.adoc[tags=other;intro-{q}, leveloffset=+1]\n\nAfter.\n";
    let dom = AcdcParser.parse(&ParseInput {
        path: Path::new("/page.adoc"),
        text,
        attributes: Vec::new(),
        includes: Arc::new(Schema),
    });
    let paragraphs: Vec<(String, Vec<String>, PathBuf)> = dom
        .walk()
        .into_iter()
        .filter_map(|block| match &block.kind {
            BlockKind::Paragraph { inlines } => Some((
                Inline::plain_text(inlines),
                block.meta.span.include_chain.clone(),
                block.meta.span.path.clone(),
            )),
            _ => None,
        })
        .collect();
    let texts: Vec<&str> = paragraphs.iter().map(|(text, ..)| text.as_str()).collect();
    assert_eq!(
        texts,
        ["Intro text.", "Intro text.", "Other text.", "After."]
    );
    assert_eq!(paragraphs[0].1, ["schema.adoc[tag=intro-x]"]);
    assert_eq!(paragraphs[1].1, ["schema.adoc[tags=other;intro-x]"]);
    assert_eq!(paragraphs[0].2, PathBuf::from("/schema.adoc"));
    // The page after the includes keeps its own spans.
    let after = &dom.walk().into_iter().last().unwrap().meta.span;
    assert_eq!(&text[after.range.start..after.range.end], "After.");
}

#[test]
fn callout_items_drop_tag_directives() {
    let text = "= Page\n\n[source,ruby]\n----\nputs 1 # <1>\n----\n<1> Prints.\n// end::x[]\n";
    let dom = AcdcParser.parse(&ParseInput::new(Path::new("/page.adoc"), text));
    let items: Vec<String> = dom
        .walk()
        .into_iter()
        .filter_map(|block| match &block.kind {
            BlockKind::CalloutList { items } => Some(
                items
                    .iter()
                    .map(|item| Inline::plain_text(&item.content))
                    .collect::<Vec<_>>(),
            ),
            _ => None,
        })
        .flatten()
        .collect();
    assert_eq!(items, ["Prints."]);
}

/// Each STEM block's and inline's notation, `true` for LaTeX, in document order.
fn stem_notations(text: &str) -> Vec<bool> {
    let dom = AcdcParser.parse(&ParseInput::new(Path::new("/page.adoc"), text));
    let mut out = Vec::new();
    fn inlines(inlines: &[Inline], out: &mut Vec<bool>) {
        for inline in inlines {
            if let Inline::Stem { latex, .. } = inline {
                out.push(*latex);
            }
        }
    }
    for block in dom.walk() {
        match &block.kind {
            BlockKind::Stem { latex, .. } => out.push(*latex),
            BlockKind::Paragraph { inlines: content } => inlines(content, &mut out),
            _ => {}
        }
    }
    out
}

#[test]
fn stem_notation_follows_the_stem_attribute() {
    // `stem` follows `:stem:`, AsciiMath by default; `asciimath` and `latexmath` name theirs.
    let block = "[stem]\n++++\nx^2\n++++\n\nInline stem:[x] latexmath:[y] asciimath:[z].\n\n[latexmath]\n++++\nx\n++++\n";
    assert_eq!(
        stem_notations(&format!("= Page\n:stem:\n\n{block}")),
        [false, false, true, false, true]
    );
    assert_eq!(
        stem_notations(&format!("= Page\n:stem: latexmath\n\n{block}")),
        [true, true, true, false, true]
    );
    assert_eq!(
        stem_notations(&format!("= Page\n:stem: asciimath\n\n{block}")),
        [false, false, true, false, true]
    );
}

/// The text a block's span covers, in the page or the partial it came from.
fn covered(block: &adoc_dom::Block, page: &str, partial: &str) -> (u32, String) {
    let span = &block.meta.span;
    let text = if span.path.ends_with("included.adoc") {
        partial
    } else {
        page
    };
    let covered = text.get(span.range.start..span.range.end).unwrap_or("?");
    (span.line, covered.replace("\r\n", "\n"))
}

#[test]
fn spans_are_the_same_with_crlf_line_endings() {
    // Files written on Windows end their lines with CRLF; every span must still cover the
    // same text, or click-to-source, scroll sync and visual edits land a byte per line off.
    let lf_page = std::fs::read_to_string(fixture("blocks.adoc")).unwrap();
    let lf_partial = std::fs::read_to_string(fixture("partials/included.adoc")).unwrap();
    let directory = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(directory.path().join("partials")).unwrap();
    let crlf = |text: &str| text.replace("\r\n", "\n").replace('\n', "\r\n");
    let page = directory.path().join("blocks.adoc");
    std::fs::write(&page, crlf(&lf_page)).unwrap();
    std::fs::write(
        directory.path().join("partials/included.adoc"),
        crlf(&lf_partial),
    )
    .unwrap();
    let crlf_page = std::fs::read_to_string(&page).unwrap();
    let crlf_partial =
        std::fs::read_to_string(directory.path().join("partials/included.adoc")).unwrap();

    let lf = parse_fixture("blocks.adoc");
    let windows = AcdcParser.parse(&ParseInput::new(&page, &crlf_page));
    let lf_blocks = lf.walk();
    let windows_blocks = windows.walk();
    assert_eq!(lf_blocks.len(), windows_blocks.len());
    for (lf_block, windows_block) in lf_blocks.iter().zip(&windows_blocks) {
        assert_eq!(
            covered(windows_block, &crlf_page, &crlf_partial),
            covered(lf_block, &lf_page, &lf_partial),
            "{}",
            lf_block.kind_name()
        );
    }
}

#[test]
fn spans_are_the_same_with_trailing_whitespace() {
    // acdc strips the whitespace at the end of each line before it parses; every span must
    // still cover the same text, or click-to-source, scroll sync and visual edits land a byte
    // per space too early, on every line after the first.
    let plain_page = std::fs::read_to_string(fixture("blocks.adoc")).unwrap();
    let plain_partial = std::fs::read_to_string(fixture("partials/included.adoc")).unwrap();
    let directory = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(directory.path().join("partials")).unwrap();
    let spaced = |text: &str| text.replace('\n', " \t \n");
    let spaced_page = spaced(&plain_page);
    let spaced_partial = spaced(&plain_partial);
    let page = directory.path().join("blocks.adoc");
    std::fs::write(&page, &spaced_page).unwrap();
    std::fs::write(
        directory.path().join("partials/included.adoc"),
        &spaced_partial,
    )
    .unwrap();
    let without_spaces = |(line, text): (u32, String)| (line, text.replace(" \t \n", "\n"));

    let plain = parse_fixture("blocks.adoc");
    let with_spaces = AcdcParser.parse(&ParseInput::new(&page, &spaced_page));
    let plain_blocks = plain.walk();
    let spaced_blocks = with_spaces.walk();
    assert_eq!(plain_blocks.len(), spaced_blocks.len());
    for (plain_block, spaced_block) in plain_blocks.iter().zip(&spaced_blocks) {
        assert_eq!(
            without_spaces(covered(spaced_block, &spaced_page, &spaced_partial)),
            covered(plain_block, &plain_page, &plain_partial),
            "{}",
            plain_block.kind_name()
        );
    }
}

#[test]
fn trailing_whitespace_with_crlf_keeps_spans() {
    let text = "One  \r\n \t\r\nTwo.\r\n\r\nThree.\r\n";
    let dom = AcdcParser.parse(&ParseInput::new(Path::new("page.adoc"), text));
    let covered: Vec<&str> = dom
        .walk()
        .iter()
        .map(|block| &text[block.meta.span.range.start..block.meta.span.range.end])
        .collect();
    assert_eq!(covered, ["One", "Two.", "Three."]);
}

#[test]
fn a_lone_carriage_return_keeps_spans() {
    // Found by the `parse_dom` fuzz target. A `\r` outside a `\r\n` makes acdc-parser trim
    // every line of all its trailing whitespace, not only spaces and tabs.
    let text = "One\r\u{c}\n\nTwo.\r\r\n\nThree.\u{2003}\n\n\u{e9}\u{e9}\n";
    let dom = AcdcParser.parse(&ParseInput::new(Path::new("page.adoc"), text));
    let covered: Vec<&str> = dom
        .walk()
        .iter()
        .map(|block| &text[block.meta.span.range.start..block.meta.span.range.end])
        .collect();
    assert_eq!(covered, ["One", "Two.", "Three.", "\u{e9}\u{e9}"]);
}

#[test]
fn an_include_linked_instead_of_read_keeps_its_span() {
    // Found by the `parse_dom` fuzz target. acdc-parser puts `link:<target>[role=include]` in
    // place of an include it takes for a URI, and gives the block offsets in that text, which
    // ran past the directive and over the block after it.
    let covered = |text: &str| -> Vec<String> {
        let dom = AcdcParser.parse(&ParseInput::new(Path::new("page.adoc"), text));
        dom.walk()
            .iter()
            .map(|block| {
                let range = block.meta.span.range;
                text.get(range.start..range.end)
                    .unwrap_or_else(|| panic!("{range:?} is not in {text:?}"))
                    .to_owned()
            })
            .collect()
    };
    assert_eq!(covered("\ninclude::po:o[]"), ["include::po:o[]"]);
    for include in [
        "include::https://example.org/a.adoc[]",
        // Longer than the link put in its place.
        "include::po:o[leveloffset=+1,lines=1..20]",
    ] {
        assert_eq!(
            covered(&format!("One.\n\n{include}\n\nTwo.\n")),
            ["One.", include, "Two."]
        );
        assert_eq!(
            covered(&format!("One.\r\n\r\n{include}  \r\n\r\nTwo.\r\n")),
            ["One.", include, "Two."]
        );
        let joined = format!("Before\n{include}\nafter.");
        assert_eq!(
            covered(&format!("{joined}\n\nTwo.\n")),
            [joined.as_str(), "Two."]
        );
    }
}

#[test]
fn a_linked_include_after_one_that_is_read_keeps_its_span() {
    struct Lines;
    impl IncludeResolver for Lines {
        fn read(&self, requested: &Path) -> Option<(PathBuf, String)> {
            let text = "Read one.\n\nRead two.\n\nRead three.\n";
            Some((requested.to_owned(), text.to_owned()))
        }
    }
    let linked = "include::https://example.org/a.adoc[]";
    let text = format!("include::lines.adoc[]\n\n{linked}\n\nTwo.\n");
    let path = Path::new("/page.adoc");
    let mut input = ParseInput::new(path, &text);
    input.includes = Arc::new(Lines);
    let dom = AcdcParser.parse(&input);
    let blocks = dom.walk();
    let covered: Vec<&str> = blocks
        .iter()
        .filter(|block| block.meta.span.path == path)
        .map(|block| &text[block.meta.span.range.start..block.meta.span.range.end])
        .collect();
    assert_eq!(blocks.len(), 5, "three blocks read, two on the page");
    assert_eq!(covered, [linked, "Two."]);
}

#[test]
fn spans_after_an_escaped_directive_are_the_files() {
    // Found by the `parse_dom` fuzz target. acdc-parser takes the backslash off an escaped
    // directive and counts offsets without it, so everything after one was placed a byte early.
    let text = "One.\n\n----\n\\include::a.adoc[]\n\\ifdef::x[]\n----\n\n\u{e9}\u{e9}\n\nTwo.\n";
    let dom = AcdcParser.parse(&ParseInput::new(Path::new("page.adoc"), text));
    let covered: Vec<&str> = dom
        .walk()
        .iter()
        .map(|block| &text[block.meta.span.range.start..block.meta.span.range.end])
        .collect();
    assert_eq!(
        covered,
        [
            "One.",
            "----\n\\include::a.adoc[]\n\\ifdef::x[]\n----",
            "\u{e9}\u{e9}",
            "Two."
        ]
    );
}

#[test]
fn an_indented_include_keeps_its_spans() {
    // `indent=` moves every line, and acdc-parser leaves the offsets where it moved them to.
    struct Indented;
    const INCLUDED: &str = "Read *one*.\n\nRead two.\n";
    impl IncludeResolver for Indented {
        fn read(&self, requested: &Path) -> Option<(PathBuf, String)> {
            Some((requested.to_owned(), INCLUDED.to_owned()))
        }
    }
    let path = Path::new("/page.adoc");
    let text =
        "First.\n\n----\ninclude::a.adoc[indent=2]\n----\n\ninclude::a.adoc[indent=0]\n\nLast.\n";
    let mut input = ParseInput::new(path, text);
    input.includes = Arc::new(Indented);
    let dom = AcdcParser.parse(&input);
    let covered: Vec<&str> = dom
        .walk()
        .iter()
        .map(|block| {
            let range = block.meta.span.range;
            let text = if block.meta.span.path == path {
                text
            } else {
                INCLUDED
            };
            &text[range.start..range.end]
        })
        .collect();
    assert_eq!(
        covered,
        [
            "First.",
            "----\ninclude::a.adoc[indent=2]\n----",
            "Read *one*.",
            "Read two.",
            "Last."
        ]
    );
}

#[test]
fn an_include_of_a_missing_file_keeps_its_span() {
    let path = Path::new("/page.adoc");
    let text = "One.\n\ninclude::missing.adoc[]\n\nTwo.\n";
    let mut input = ParseInput::new(path, text);
    input.includes = Arc::new(NoIncludes);
    let dom = AcdcParser.parse(&input);
    let covered: Vec<&str> = dom
        .walk()
        .iter()
        .map(|block| &text[block.meta.span.range.start..block.meta.span.range.end])
        .collect();
    assert_eq!(covered, ["One.", "include::missing.adoc[]", "Two."]);
}

#[test]
fn a_long_run_of_marks_is_shown_as_source() {
    // Found by the `parse_dom` fuzz target. acdc-parser nests two marks of a run in the next
    // two, so a long run overflowed the stack, which ends the app: no panic, nothing to catch.
    for mark in ["*", "`", "#"] {
        let run = mark.repeat(5000);
        for text in [
            format!("One.\n\nTwo {run}\n"),
            format!("== Head {run}\n"),
            format!("|===\n|a {run}\n|===\n"),
            format!("[subs=quotes]\n----\nx {run}\n----\n"),
        ] {
            let dom = AcdcParser.parse(&ParseInput::new(Path::new("/page.adoc"), &text));
            let shown = match &dom.blocks[..] {
                [block] => match &block.kind {
                    BlockKind::Unsupported { source, .. } => Some(source),
                    _ => None,
                },
                _ => None,
            };
            assert_eq!(shown, Some(&text), "the page as it is written");
            assert!(dom.warnings[0].message.contains(mark), "{:?}", dom.warnings);
        }
    }
    // Runs of what does not nest are read however long.
    let text = format!("a {}\n\n{}\n\nb\n", "-".repeat(5000), "_".repeat(300));
    let dom = AcdcParser.parse(&ParseInput::new(Path::new("/page.adoc"), &text));
    assert_eq!(dom.walk().len(), 3);
}

#[test]
fn an_included_file_with_a_long_run_of_marks_is_not_read() {
    struct Stars;
    impl IncludeResolver for Stars {
        fn read(&self, requested: &Path) -> Option<(PathBuf, String)> {
            let text = format!("Read {}\n", "*".repeat(5000));
            Some((requested.to_owned(), text))
        }
    }
    let text = "One.\n\ninclude::a.adoc[]\n\nTwo.\n";
    let mut input = ParseInput::new(Path::new("/page.adoc"), text);
    input.includes = Arc::new(Stars);
    let dom = AcdcParser.parse(&input);
    let covered: Vec<&str> = dom
        .walk()
        .iter()
        .map(|block| &text[block.meta.span.range.start..block.meta.span.range.end])
        .collect();
    assert_eq!(covered, ["One.", "include::a.adoc[]", "Two."]);
    assert!(
        dom.warnings
            .iter()
            .any(|warning| warning.span.as_ref().is_some_and(|span| span.line == 3)),
        "{:?}",
        dom.warnings
    );
}

/// `levels` of one kind of nesting around a word.
fn nested(kind: &str, levels: usize) -> String {
    // Each fence is longer than those inside it, as blocks of one kind need to be.
    let fences = |fence: &dyn Fn(usize) -> String| {
        let open: Vec<String> = (0..levels).map(|level| fence(levels - level)).collect();
        let close: Vec<&str> = open.iter().rev().map(|line| line.trim_start()).collect();
        format!("{}word\n{}", open.concat(), close.concat())
    };
    let list = |marker: &dyn Fn(usize) -> String| -> String {
        (1..=levels)
            .map(|level| format!("{} word\n", marker(level)))
            .collect()
    };
    match kind {
        "examples" => fences(&|length| format!("{}\n", "=".repeat(3 + length))),
        "quotes" => fences(&|length| format!("{}\n", "_".repeat(3 + length))),
        "Markdown quotes" => format!("{}word\n", "> ".repeat(levels)),
        "numbered lists" => list(&|level| ".".repeat(level)),
        "mixed lists" => list(&|level| ["*", "."][level % 2].repeat(level.div_ceil(2))),
        "blocks in lists" => {
            let mut text = String::new();
            for level in 0..levels / 2 {
                text += &format!("* word\n+\n{}\n", "=".repeat(4 + levels - level));
            }
            text + "word\n"
        }
        "links" => format!(
            "{}word{}\n",
            "https://a.b[".repeat(levels),
            "]".repeat(levels)
        ),
        "footnotes" => format!(
            "{}word{}\n",
            "footnote:[".repeat(levels),
            "]".repeat(levels)
        ),
        _ => unreachable!("{kind}"),
    }
}

const NESTED: [&str; 8] = [
    "examples",
    "quotes",
    "Markdown quotes",
    "numbered lists",
    "mixed lists",
    "blocks in lists",
    "links",
    "footnotes",
];

/// Runs `check` with room for a debug build's frames, several times a release build's.
fn with_a_large_stack(check: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(64 * 1024 * 1024)
        .spawn(check)
        .expect("a thread")
        .join()
        .expect("the check passed");
}

fn shown_as_source(dom: &Dom, text: &str) -> bool {
    matches!(&dom.blocks[..], [Block { kind: BlockKind::Unsupported { source, .. }, .. }] if source == text)
}

#[test]
fn a_page_nested_too_deeply_is_shown_as_source() {
    // acdc-parser calls itself for each level, so a deep page overflowed the stack, which ends
    // the app: no panic, nothing to catch. `vendor/acdc-parser` is patched to refuse it.
    with_a_large_stack(|| {
        for kind in NESTED {
            let text = format!("First.\n\n{}\nLast.\n", nested(kind, 400));
            let dom = AcdcParser.parse(&ParseInput::new(Path::new("/page.adoc"), &text));
            assert!(shown_as_source(&dom, &text), "{kind}: the page as written");
            let message = &dom.warnings[0].message;
            assert!(message.contains("nested too deeply"), "{kind}: {message}");
        }
    });
}

#[test]
fn a_page_nested_as_deeply_as_is_read_loses_nothing() {
    with_a_large_stack(|| {
        for kind in NESTED {
            let text = format!("First.\n\n{}\nLast.\n", nested(kind, 50));
            let dom = AcdcParser.parse(&ParseInput::new(Path::new("/page.adoc"), &text));
            assert!(!shown_as_source(&dom, &text), "{kind}: {:?}", dom.warnings);
        }
        // The longest run of marks that is read, some way into a page's blocks.
        for mark in ["*", "`", "#"] {
            let text = format!("{}a {} b\n", "> ".repeat(8), mark.repeat(200));
            let dom = AcdcParser.parse(&ParseInput::new(Path::new("/page.adoc"), &text));
            assert!(!shown_as_source(&dom, &text), "{mark}: {:?}", dom.warnings);
        }
    });
}

#[test]
fn an_included_file_nested_too_deeply_is_named() {
    struct Deep;
    impl IncludeResolver for Deep {
        fn read(&self, requested: &Path) -> Option<(PathBuf, String)> {
            Some((requested.to_owned(), nested("quotes", 400)))
        }
    }
    with_a_large_stack(|| {
        let text = "One.\n\ninclude::deep.adoc[]\n\nTwo.\n";
        let mut input = ParseInput::new(Path::new("/page.adoc"), text);
        input.includes = Arc::new(Deep);
        let dom = AcdcParser.parse(&input);
        assert!(shown_as_source(&dom, text));
        let message = &dom.warnings[0].message;
        assert!(message.contains("deep.adoc"), "{message}");
    });
}

#[test]
fn unpaired_backticks_in_a_block_with_attributes_are_kept() {
    // Found by the `parse_dom` fuzz target. acdc-parser 0.11.0 took code quoted by one backtick
    // for code quoted by two when it began with another: it panicked on a run of three, and cut
    // a character from the rest. `vendor/acdc-parser` is patched; the text is Asciidoctor's.
    for line in [
        "``` {v}",
        "```` {v}",
        "``a` {v}",
        "``ab` {v}",
        "``abc` {v}",
        "x ``ab`c` {v}",
        "````x`` {v}",
        "```x`` {v}",
        "``x``` {v}",
        "```` ab ` {v}",
        "`{v}` ``x`",
        // Pairs, which were read as they are written before the patch.
        "``ab`` {v}",
        "```ab``` {v}",
        "```{v}```",
        "```\ncurl {v}\n```",
    ] {
        let text = format!(":v: 1.2\n\n[subs=attributes]\n----\n{line}\n----\n");
        let dom = AcdcParser.parse(&ParseInput::new(Path::new("/page.adoc"), &text));
        assert_eq!(listings(&dom), [line.replace("{v}", "1.2")], "{line}");
    }
}

/// The text of the page's last paragraph, the page having been read without a warning.
fn last_paragraph(text: &str) -> String {
    let dom = AcdcParser.parse(&ParseInput::new(Path::new("/page.adoc"), text));
    assert!(dom.warnings.is_empty(), "{text}: {:?}", dom.warnings);
    dom.walk()
        .into_iter()
        .rev()
        .find_map(|block| match &block.kind {
            BlockKind::Paragraph { inlines } => Some(Inline::plain_text(inlines)),
            _ => None,
        })
        .unwrap()
}

#[test]
fn an_escaped_passthrough_in_a_quote_is_read_by_the_character_before_it() {
    // Found by the `parse_dom` fuzz target. For an escaped `++` acdc-parser 0.11.0 looks at the
    // character before it to see whether single pluses still quote, but looked that up in the
    // wrong place in a Markdown-style quote: it panicked inside a character of several bytes, and
    // lost pluses elsewhere. `vendor/acdc-parser` is patched; the text is Asciidoctor's.
    for (line, shown) in [
        ("—\\++ ++", "—+ +"),
        ("— \\++b++", "— +b+"),
        ("é\\++ ++", "é++ ++"),
        ("ab\\++ ++", "ab++ ++"),
        ("a \\++ ++", "a + +"),
        ("(\\+++b+++", "(++b++"),
        ("\\++ ++", "+ +"),
    ] {
        for quote in ["> ", "> > ", "> One.\n> ", ""] {
            let text = format!("Café.\n\n{quote}{line}\n");
            let paragraph = last_paragraph(&text);
            assert_eq!(
                paragraph.trim_start_matches("One.").trim_start(),
                shown,
                "{text}"
            );
        }
    }
}

#[test]
fn an_escaped_passthrough_in_an_image_address_is_read_after_any_text() {
    // The same look-up, which for an address was made at the start of the page.
    let text = "123456é page.\n\nimage::https://e.com/a\\++b++.png[]\n";
    let dom = AcdcParser.parse(&ParseInput::new(Path::new("/page.adoc"), text));
    assert!(!shown_as_source(&dom, text), "{:?}", dom.warnings);
}

#[test]
fn an_attribute_in_a_quote_or_cell_is_read_beside_any_character() {
    // Found by the `parse_dom` fuzz target. acdc-parser 0.11.0 took a reference's source from the
    // page, at an offset that is short where characters were taken out of the text: the `> ` of a
    // Markdown-style quote, the backslash of `\\|` in a cell. It panicked inside a character of
    // several bytes. `vendor/acdc-parser` is patched.
    for (line, shown) in [
        ("“{v}”", "“1.2”"),
        ("a – {v}", "a – 1.2"),
        ("é{v} é {v}", "é1.2 é 1.2"),
        ("é\\{v}", "é{v}"),
        ("– `{v}`", "– 1.2"),
        ("日{v}", "日1.2"),
    ] {
        for (before, after) in [
            ("> ", ""),
            ("> > ", ""),
            ("> One.\n>\n> ", ""),
            ("> é\n>\n> ", ""),
            ("|===\n|\\| ", "\n|==="),
            ("|===\na|\\| ", "\n|==="),
            ("", ""),
        ] {
            let text = format!(":v: 1.2\n\n{before}{line}{after}\n");
            let paragraph = last_paragraph(&text);
            assert_eq!(paragraph.trim_start_matches("| "), shown, "{text}");
        }
    }
}

#[test]
fn marks_round_an_attribute_are_kept_in_every_paragraph_of_a_quote() {
    // The same offsets, rounded back to a whole character, put the attribute's value a byte or
    // two from where it is, so the marks round it were shown as text.
    for before in ["é", "aé", "日", "a日", "ab日", "日日", "😀", "ab😀"] {
        for line in ["“_{v}_", "“*{v}*", "“#{v}#", "日_{v}_ b"] {
            let dom = |text: &str| {
                let dom = AcdcParser.parse(&ParseInput::new(Path::new("/page.adoc"), text));
                assert!(dom.warnings.is_empty(), "{text}: {:?}", dom.warnings);
                dom
            };
            let marked = |dom: &Dom| {
                dom.walk().into_iter().any(|block| match &block.kind {
                    BlockKind::Paragraph { inlines } => inlines
                        .iter()
                        .any(|inline| !matches!(inline, Inline::Text(_))),
                    _ => false,
                })
            };
            let quote = format!(":v: é w\n\n> {before}\n>\n> {before}\n>\n> {line}.\n");
            let plain = format!(":v: é w\n\n{before}\n\n{before}\n\n{line}.\n");
            assert_eq!(marked(&dom(&quote)), marked(&dom(&plain)), "{quote}");
        }
    }
}

/// The targets of the bare URLs in the page's paragraphs, parsed on a thread with a worker's
/// stack, or a failure once `deadline` has passed with the parse still running.
fn bare_url_targets(text: &str, deadline: std::time::Duration) -> Vec<String> {
    let (sender, receiver) = std::sync::mpsc::channel();
    let owned = text.to_owned();
    std::thread::Builder::new()
        .stack_size(2 * 1024 * 1024)
        .spawn(move || {
            let dom = AcdcParser.parse(&ParseInput::new(Path::new("/page.adoc"), &owned));
            let targets: Vec<String> = dom
                .walk()
                .into_iter()
                .filter_map(|block| match &block.kind {
                    BlockKind::Paragraph { inlines } => Some(inlines.clone()),
                    _ => None,
                })
                .flatten()
                .filter_map(|inline| match inline {
                    Inline::Link { target, .. } => Some(target),
                    _ => None,
                })
                .collect();
            let _ = sender.send(targets);
        })
        .expect("a thread");
    receiver
        .recv_timeout(deadline)
        .unwrap_or_else(|_| panic!("still parsing after {deadline:?}: {:.40}…", text))
}

#[test]
fn a_bare_url_before_unclosed_parentheses_is_read_at_once() {
    // Each `(` could open a group or stand alone, and with none closed acdc-parser tried both at
    // every one: twice the time for each `(`, so 30 of them took minutes (the fuzzer's
    // `parse_dom` timeout). Each group also took a level of the stack.
    let deadline = std::time::Duration::from_secs(10);
    for count in [40, 100, 100_000] {
        let parentheses = "(".repeat(count);
        let text = format!("a http://x{parentheses}\n");
        assert_eq!(
            bare_url_targets(&text, deadline),
            [format!("http://x{parentheses}")],
            "{count} parentheses"
        );
    }
    let text = format!(
        "With a https://example.com/in-ce{}ll[link in a cell].\n",
        "(".repeat(80)
    );
    assert_eq!(bare_url_targets(&text, deadline).len(), 1);
}

#[test]
fn a_bare_url_keeps_only_the_parentheses_it_opens() {
    let deadline = std::time::Duration::from_secs(10);
    for (text, target) in [
        (
            "see http://e.org/wiki/Foo_(bar_(baz)) now",
            "http://e.org/wiki/Foo_(bar_(baz))",
        ),
        ("(see http://e.org) now", "http://e.org"),
        ("(see http://e.org/a(b)) now", "http://e.org/a(b)"),
        ("at http://e.org/a(b)c) d", "http://e.org/a(b)c"),
        ("at http://e.org/a((b) c", "http://e.org/a((b)"),
        ("at http://e.org/a(b(c d", "http://e.org/a(b(c"),
        ("at http://e.org/a(b.) c", "http://e.org/a(b.)"),
        ("at http://e.org/a(b. c", "http://e.org/a(b"),
        ("at http://e.org. Then", "http://e.org"),
        ("at http://e.org/a.b, c", "http://e.org/a.b"),
        ("at http://e.org/a.). c", "http://e.org/a"),
        ("at http://e.org/a(.(b)) c", "http://e.org/a(.(b))"),
    ] {
        assert_eq!(
            bare_url_targets(&format!("{text}\n"), deadline),
            [target],
            "{text}"
        );
    }
}
