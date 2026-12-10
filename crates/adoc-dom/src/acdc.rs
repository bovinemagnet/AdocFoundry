//! The acdc-parser implementation of [`DocumentParser`].

use std::{
    collections::HashMap,
    io::Cursor,
    panic::{catch_unwind, AssertUnwindSafe},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use acdc_parser as acdc;
use adoc_core::{LineIndex, SourceRange};

use crate::{model::*, DocumentParser, IncludeResolver, ParseInput};

/// Block styles that name a diagram for `adoc-diagrams`, as Asciidoctor Diagram does.
pub const DIAGRAM_STYLES: &[&str] = &[
    "mermaid",
    "plantuml",
    "graphviz",
    "dot",
    "ditaa",
    "d2",
    "svgbob",
    "nomnoml",
    "pikchr",
    "vega",
    "vegalite",
    "wavedrom",
    "bytefield",
    "erd",
    "blockdiag",
    "seqdiag",
    "actdiag",
    "nwdiag",
    "structurizr",
    "bpmn",
    "tikz",
    "a2s",
];

pub struct AcdcParser;

impl DocumentParser for AcdcParser {
    fn name(&self) -> &'static str {
        "acdc"
    }

    fn parse(&self, input: &ParseInput<'_>) -> Dom {
        let page = input.path.to_path_buf();
        catch_unwind(AssertUnwindSafe(|| parse(input))).unwrap_or_else(|_| Dom {
            blocks: vec![unsupported_page(&page, input.text)],
            warnings: vec![DomWarning {
                message: "the parser failed on this document".to_owned(),
                span: None,
            }],
            ..Dom::default()
        })
    }
}

pub(crate) fn unsupported_page(page: &Path, text: &str) -> Block {
    Block {
        meta: BlockMeta {
            span: SourceSpan {
                path: page.to_path_buf(),
                range: SourceRange::new(0, text.len()),
                line: 1,
                include_chain: Vec::new(),
            },
            ..BlockMeta::default()
        },
        kind: BlockKind::Unsupported {
            name: "document".to_owned(),
            source: text.to_owned(),
        },
    }
}

/// Requested include path → the file the resolver actually read, so spans name real files and end
/// on character boundaries in them.
type ResolvedIncludes = Arc<Mutex<HashMap<PathBuf, Resolved>>>;

/// An included file as read: its real path, its text, and that text as acdc reads it.
type Resolved = (PathBuf, Arc<str>, Arc<AsRead>);

/// A file's text as acdc reads it, to find what acdc's positions are in the file.
///
/// The line and column of a position are the file's. Its byte offset is not always: acdc counts
/// it in what it makes of the file, where an escaped directive has lost its backslash, an include
/// that is not read is a longer link or message, and `indent=` has moved every line.
struct AsRead {
    text: String,
    lines: LineIndex,
    /// For [`original_offset`].
    removed: Vec<usize>,
}

impl AsRead {
    fn new(text: &str) -> Self {
        let (text, removed) = as_acdc_reads(text);
        Self {
            lines: LineIndex::new(&text),
            text,
            removed,
        }
    }

    /// Where the 1-based `line` starts, and its text.
    fn line(&self, line: u32) -> Option<(usize, &str)> {
        let line = usize::try_from(line).ok()?.checked_sub(1)?;
        let start = self.lines.line_start(line)?;
        Some((start, self.text.get(start..)?.split('\n').next()?))
    }

    /// The offset here of the character at `position`: the line's last when acdc put something
    /// longer in the line's place.
    fn offset(&self, position: &acdc::Position) -> Option<usize> {
        let (start, line) = self.line(position.line)?;
        let column = usize::try_from(position.column).ok()?.checked_sub(1)?;
        let in_line = line
            .char_indices()
            .map(|(index, _)| index)
            .chain([line.len()])
            .nth(column)
            .or_else(|| line.char_indices().next_back().map(|(index, _)| index))
            .unwrap_or(0);
        Some(start + in_line)
    }

    /// The include directive on `line`, when acdc may have put `link:<target>[role=include]` in
    /// its place, as it does for a target that is a URI, written out or through attributes, and
    /// that is not read. The link can be shorter than the directive, which is what is covered.
    fn linked_include(&self, line: u32) -> Option<SourceRange> {
        let (start, directive) = self.line(line)?;
        let (target, _) = directive.strip_prefix("include::")?.split_once('[')?;
        let resource = target.contains('$') && !target.contains('{');
        (directive.ends_with(']') && target.contains([':', '{']) && !resource)
            .then(|| SourceRange::new(start, start + directive.len()))
    }
}

/// `text` as acdc reads it: each `\r\n` as `\n` and no spaces or tabs at the end of a line, and
/// where each byte was removed: the offset of the line's end in the text without them, once per
/// byte. acdc's offsets are in the text without them; [`original_offset`] maps one back to the
/// file's.
///
/// A `\r` left after that (one not ending a line) makes acdc trim every line of all its
/// trailing whitespace instead, so then that is removed too.
fn as_acdc_reads(text: &str) -> (String, Vec<usize>) {
    let read = |all_whitespace: bool| {
        let mut out = String::with_capacity(text.len());
        let mut removed = Vec::new();
        for line in text.split_inclusive('\n') {
            let (content, end) = match line.strip_suffix("\r\n") {
                Some(content) => (content, "\n"),
                None => match line.strip_suffix('\n') {
                    Some(content) => (content, "\n"),
                    None => (line, ""),
                },
            };
            let kept = if all_whitespace {
                content.trim_end()
            } else {
                content.trim_end_matches([' ', '\t'])
            };
            out.push_str(kept);
            removed.extend(std::iter::repeat_n(
                out.len(),
                line.len() - kept.len() - end.len(),
            ));
            out.push_str(end);
        }
        (out, removed)
    };
    let (out, removed) = read(false);
    if out.contains('\r') {
        read(true)
    } else {
        (out, removed)
    }
}

/// The file's offset of acdc's `offset`: past every removed byte before it, and past those at
/// it too when `inclusive` (the offset of a character a span ends with).
fn original_offset(removed: &[usize], offset: usize, inclusive: bool) -> usize {
    offset + removed.partition_point(|&at| if inclusive { at <= offset } else { at < offset })
}

/// The longest run of one mark acdc is given. A run of 200 takes it under 1 MB of stack and one
/// of 1,000 more than the 2 MB of a worker's; what it returns is nested as deep, for whatever
/// draws or frees it.
const MAX_MARKS: usize = 200;

/// Why `text` cannot be parsed: a run of more than [`MAX_MARKS`] of a mark acdc nests in itself,
/// two at a time. It recurses into each, and a stack overflow ends the process.
fn too_many_marks(text: &str) -> Option<String> {
    text.lines().zip(1..).find_map(|(line, number)| {
        let run = line
            .as_bytes()
            .chunk_by(|a, b| a == b)
            .find(|run| run.len() > MAX_MARKS && matches!(run[0], b'*' | b'`' | b'#'))?;
        Some(format!(
            "line {number} has {} `{}` in a row, more than the {MAX_MARKS} that can be read",
            run.len(),
            char::from(run[0])
        ))
    })
}

fn parse(input: &ParseInput<'_>) -> Dom {
    let page = input.path.to_path_buf();
    if let Some(problem) = too_many_marks(input.text) {
        return failed(&page, input.text, &problem);
    }
    let base = page.parent().map_or_else(PathBuf::new, Path::to_path_buf);
    // acdc joins targets onto an absolute base; resolvers are asked beside the page as it
    // was given, which may be relative.
    // Resolved without touching the file system, as acdc resolves the base it joins include
    // targets onto.
    let absolute_base =
        adoc_core::normalize_path(&std::path::absolute(&base).unwrap_or_else(|_| base.clone()));
    let resolved: ResolvedIncludes = Arc::default();
    let loader = {
        let resolver: Arc<dyn IncludeResolver> = input.includes.clone();
        let resolved = resolved.clone();
        let base = base.clone();
        acdc::IncludeLoader::custom(move |target: &acdc::IncludeSourceTarget| {
            let acdc::IncludeSourceTarget::File(requested) = target else {
                return Err(acdc::IncludeSourceError::new(
                    acdc::IncludeSourceErrorKind::NotFound,
                    "remote includes are not read",
                ));
            };
            let asked = match requested.strip_prefix(&absolute_base) {
                Ok(rest) if absolute_base != base => base.join(rest),
                _ => requested.clone(),
            };
            let (asked, tags) = carried_tags(&unprotect(&asked));
            match resolver.read(&asked) {
                Some((path, text)) => {
                    // Tags carried in the target are selected here; spans index the selection.
                    let text = match &tags {
                        Some(tags) => select_tagged(&text, tags),
                        None => text,
                    };
                    if let Some(problem) = too_many_marks(&text) {
                        return Err(acdc::IncludeSourceError::new(
                            acdc::IncludeSourceErrorKind::Unavailable,
                            problem,
                        ));
                    }
                    let read = AsRead::new(&text);
                    let protected = for_acdc(&read.text);
                    if let Ok(mut map) = resolved.lock() {
                        map.insert(
                            requested.clone(),
                            (path, Arc::from(text.as_str()), Arc::new(read)),
                        );
                    }
                    Ok(acdc::IncludeSource::from_reader(Cursor::new(
                        protected.into_bytes(),
                    )))
                }
                None => Err(acdc::IncludeSourceError::new(
                    acdc::IncludeSourceErrorKind::NotFound,
                    "include target not found",
                )),
            }
        })
    };
    let options = acdc::Options::builder()
        .with_safe_mode(acdc::SafeMode::Unsafe)
        .with_base_dir(&base)
        .with_include_loader(loader)
        .with_attributes(
            input
                .attributes
                .iter()
                .map(|(name, value)| (name.clone(), value.clone())),
        )
        .build();
    let options = match options {
        Ok(options) => options,
        Err(error) => return failed(&page, input.text, &error.to_string()),
    };
    let page_read = AsRead::new(input.text);
    let protected = for_acdc(&page_read.text);
    let parsed = match acdc::parse(&protected, &options) {
        Ok(parsed) => parsed,
        Err(error) => return failed(&page, input.text, &error.to_string()),
    };
    let resolved = resolved.lock().map(|map| map.clone()).unwrap_or_default();
    let converter = Converter {
        parsed: &parsed,
        page,
        page_text: input.text,
        page_read,
        resolved,
        verbatim: std::cell::Cell::new(false),
        heading_ids: std::cell::RefCell::default(),
        sectnums: std::cell::Cell::new(None),
    };
    converter.document()
}

/// Stands in for `:` inside Antora resource ids in include targets while acdc parses.
const PROTECTED_COLON: char = '\u{1}';

/// `text` with the colons of each include target that is a qualified Antora resource id
/// (`module:family$path`, `component:module:family$path`) replaced by [`PROTECTED_COLON`].
///
/// A stock processor reads `module:` as a URI scheme and links the include instead of reading
/// it; Antora resolves it as a resource. The placeholder is one byte, like the colon, so every
/// offset in the text is unchanged.
fn protect_resource_ids(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for line in text.split_inclusive('\n') {
        let target = line
            .strip_prefix("include::")
            .and_then(|rest| rest.split_once('['))
            .map(|(target, _)| target)
            .filter(|target| target.contains('$') && target.contains(':'));
        match target {
            Some(target) => {
                let start = "include::".len();
                out.push_str(&line[..start]);
                out.push_str(&target.replace(':', &PROTECTED_COLON.to_string()));
                out.push_str(&line[start + target.len()..]);
            }
            None => out.push_str(line),
        }
    }
    out
}

/// Stands in, at the end of an include target, for a space taken out of its attribute list.
const PROTECTED_SPACE: char = '\u{2}';

/// `text` rewritten where acdc rejects what Asciidoctor reads, keeping every line's length so
/// spans are unchanged: tags named through attributes carried in their include's target,
/// include attribute lists tidied, and tabs after section title markers.
fn for_acdc(text: &str) -> String {
    untab_section_titles(&tidy_include_attributes(&protect_resource_ids(
        &carry_attribute_tags(text),
    )))
}

/// Brackets, in an include target, the tags the include selects: `x` [`TAG_MARK`] tags
/// [`TAG_MARK`] `.adoc`, the tags separated by `;`.
const TAG_MARK: char = '\u{3}';

/// `text` with each include whose `tag=` or `tags=` names an attribute (`tag=name-{ref}`)
/// rewritten to carry the tags in its target, before the file's extension.
///
/// Asciidoctor substitutes attributes in the whole include line; acdc substitutes them in the
/// target only, so a tag written with an attribute selects nothing. In the target the tags are
/// substituted with it, and the loader selects them ([`select_tagged`]). The line keeps its
/// length, padded with [`PROTECTED_SPACE`]s. Wildcards and negated tags are left to acdc.
fn carry_attribute_tags(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for line in text.split_inclusive('\n') {
        match carried_line(line.trim_end_matches(['\r', '\n'])) {
            Some(carried) => {
                out.push_str(&carried);
                out.push_str(&line[line.trim_end_matches(['\r', '\n']).len()..]);
            }
            None => out.push_str(line),
        }
    }
    out
}

/// `content`, an include directive line, with its attribute-named tags carried in its target;
/// `None` when it has none, or they cannot be carried in the same length.
fn carried_line(content: &str) -> Option<String> {
    let start = "include::".len();
    let open = start + content.strip_prefix("include::")?.find('[')?;
    if !content.ends_with(']') {
        return None;
    }
    let target = &content[start..open];
    let list = &content[open + 1..content.len() - 1];
    let entries = split_attributes(list);
    let (index, tags) = entries.iter().enumerate().find_map(|(index, entry)| {
        let (name, value) = entry.trim().split_once('=')?;
        let value = value.trim().trim_matches('"');
        (matches!(name.trim(), "tag" | "tags")
            && value.contains('{')
            && !value.contains(['*', '!', TAG_MARK]))
        .then(|| (index, value.replace(',', ";")))
    })?;
    // Before the extension, so the file keeps its type.
    let name = target.rfind('/').map_or(0, |slash| slash + 1);
    let dot = name + target[name..].rfind('.')?;
    if target[dot..].contains('{') {
        return None;
    }
    let rest: Vec<&str> = entries
        .iter()
        .enumerate()
        .filter(|(other, _)| *other != index)
        .map(|(_, entry)| entry.trim_start())
        .collect();
    let head = format!("include::{}{TAG_MARK}{tags}", &target[..dot]);
    let tail = format!("{TAG_MARK}{}[{}]", &target[dot..], rest.join(","));
    let padding = content.len().checked_sub(head.len() + tail.len())?;
    let mut carried = head;
    carried.extend(std::iter::repeat_n(PROTECTED_SPACE, padding));
    carried.push_str(&tail);
    Some(carried)
}

/// `path` without the tags it carries ([`carry_attribute_tags`]), and the tags.
fn carried_tags(path: &Path) -> (PathBuf, Option<Vec<String>>) {
    let text = path.to_string_lossy();
    let Some((before, rest)) = text.split_once(TAG_MARK) else {
        return (path.to_path_buf(), None);
    };
    let Some((tags, after)) = rest.split_once(TAG_MARK) else {
        return (path.to_path_buf(), None);
    };
    let tags = tags
        .replace(PROTECTED_SPACE, "")
        .split(';')
        .map(str::trim)
        .filter(|tag| !tag.is_empty())
        .map(str::to_owned)
        .collect();
    (PathBuf::from(format!("{before}{after}")), Some(tags))
}

/// An include target as the user reads it: carried tags shown as an attribute list,
/// `schema.adoc[tag=name]`.
fn shown_target(file: &str) -> String {
    let file = file
        .replace(PROTECTED_COLON, ":")
        .replace(PROTECTED_SPACE, "");
    let (path, tags) = carried_tags(Path::new(&file));
    match tags {
        Some(tags) if tags.len() == 1 => format!("{}[tag={}]", path.display(), tags[0]),
        Some(tags) => format!("{}[tags={}]", path.display(), tags.join(";")),
        None => file,
    }
}

/// A block's `subs` value as an attribute list would give it: `none` for no substitutions.
fn written_subs(subs: &acdc::SubstitutionSpec) -> String {
    let entries: Vec<String> = match subs {
        acdc::SubstitutionSpec::Source(entries) => entries.clone(),
        acdc::SubstitutionSpec::Explicit(list) => list.iter().map(ToString::to_string).collect(),
        acdc::SubstitutionSpec::Modifiers(ops) => ops.iter().map(ToString::to_string).collect(),
    };
    if entries.is_empty() {
        "none".to_owned()
    } else {
        entries.join(",")
    }
}

/// The lines of `text` inside the regions tagged with any of `tags`, as Asciidoctor selects
/// them: every tag directive line (`tag::name[]`, `end::name[]`) is left out.
fn select_tagged(text: &str, tags: &[String]) -> String {
    let mut open: Vec<String> = Vec::new();
    let mut out = String::with_capacity(text.len());
    for line in text.split_inclusive('\n') {
        if let Some((end, name)) = tag_directive(line) {
            if end {
                if let Some(at) = open.iter().rposition(|tag| *tag == name) {
                    open.remove(at);
                }
            } else {
                open.push(name);
            }
            continue;
        }
        if open.iter().any(|tag| tags.contains(tag)) {
            out.push_str(line);
        }
    }
    out
}

/// The tag directive in `line`, if any: whether it ends a region, and the region's name.
fn tag_directive(line: &str) -> Option<(bool, String)> {
    let line = line.trim_end();
    ["tag::", "end::"].iter().find_map(|marker| {
        let at = line.find(marker)?;
        let name = line[at + marker.len()..].strip_suffix("[]")?;
        (!name.is_empty() && !name.contains(char::is_whitespace))
            .then(|| (*marker == "end::", name.to_owned()))
    })
}

/// The include attributes acdc reads; Asciidoctor ignores any other.
const INCLUDE_ATTRIBUTES: &[&str] = &[
    "encoding",
    "indent",
    "leveloffset",
    "lines",
    "opts",
    "tag",
    "tags",
];

/// `text` with each include's attribute list tidied: the spaces after its commas and every
/// attribute acdc does not read (`subs=`, positional values) taken out, and as many
/// [`PROTECTED_SPACE`]s put at the end of its target. acdc rejects `[tag=a, leveloffset=+1]`
/// and `[subs="attributes+"]`, which Asciidoctor reads. The line keeps its length, so only
/// offsets inside it move.
fn tidy_include_attributes(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for line in text.split_inclusive('\n') {
        let content = line.trim_end_matches(['\r', '\n']);
        let open = content
            .strip_prefix("include::")
            .and_then(|rest| rest.find('['))
            .map(|open| "include::".len() + open)
            .filter(|_| content.ends_with(']'));
        let Some(open) = open else {
            out.push_str(line);
            continue;
        };
        let list = &content[open + 1..content.len() - 1];
        let kept: Vec<&str> = split_attributes(list)
            .into_iter()
            .map(str::trim_start)
            .filter(|entry| {
                entry
                    .split_once('=')
                    .is_some_and(|(name, _)| INCLUDE_ATTRIBUTES.contains(&name.trim()))
            })
            .collect();
        let tidied = kept.join(",");
        if tidied.len() == list.len() {
            out.push_str(line);
            continue;
        }
        out.push_str(&content[..open]);
        out.extend(std::iter::repeat_n(
            PROTECTED_SPACE,
            list.len() - tidied.len(),
        ));
        out.push('[');
        out.push_str(&tidied);
        out.push(']');
        out.push_str(&line[content.len()..]);
    }
    out
}

/// An attribute list's entries, split at commas outside double quotes.
fn split_attributes(list: &str) -> Vec<&str> {
    let mut entries = Vec::new();
    let (mut start, mut quoted) = (0, false);
    for (index, character) in list.char_indices() {
        match character {
            '"' => quoted = !quoted,
            ',' if !quoted => {
                entries.push(&list[start..index]);
                start = index + 1;
            }
            _ => {}
        }
    }
    if start < list.len() || !entries.is_empty() {
        entries.push(&list[start..]);
    }
    entries
}

/// `text` with the tab between a section title's `=` markers and its text made a space, outside
/// verbatim blocks: acdc misreads `===<tab>Title`, which Asciidoctor reads as a section.
fn untab_section_titles(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut verbatim: Option<&str> = None;
    for line in text.split_inclusive('\n') {
        let content = line.trim_end_matches(['\r', '\n']);
        if let Some(delimiter) = verbatim {
            if content == delimiter {
                verbatim = None;
            }
            out.push_str(line);
            continue;
        }
        if is_verbatim_delimiter(content) {
            verbatim = Some(content);
            out.push_str(line);
            continue;
        }
        let markers = content.bytes().take_while(|byte| *byte == b'=').count();
        if (1..=6).contains(&markers) && content[markers..].starts_with('\t') {
            out.push_str(&content[..markers]);
            out.push(' ');
            out.push_str(&line[markers + 1..]);
        } else {
            out.push_str(line);
        }
    }
    out
}

/// A delimiter line of a block whose content is not parsed: listing, literal, passthrough or
/// comment, four or more of the same character.
fn is_verbatim_delimiter(line: &str) -> bool {
    line.len() >= 4
        && ['-', '.', '+', '/']
            .into_iter()
            .any(|delimiter| line.chars().all(|character| character == delimiter))
}

/// A requested path with protected colons restored and protected spaces taken out.
fn unprotect(path: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    if text.contains([PROTECTED_COLON, PROTECTED_SPACE]) {
        PathBuf::from(
            text.replace(PROTECTED_COLON, ":")
                .replace(PROTECTED_SPACE, ""),
        )
    } else {
        path.to_path_buf()
    }
}

fn failed(page: &Path, text: &str, message: &str) -> Dom {
    Dom {
        blocks: vec![unsupported_page(page, text)],
        warnings: vec![DomWarning {
            message: message.to_owned(),
            span: None,
        }],
        ..Dom::default()
    }
}

struct Converter<'p> {
    parsed: &'p acdc::ParseResult,
    page: PathBuf,
    page_text: &'p str,
    page_read: AsRead,
    resolved: HashMap<PathBuf, Resolved>,
    /// Set while converting verbatim content, which takes no replacements.
    verbatim: std::cell::Cell<bool>,
    /// The section and discrete heading ids so far, for a discrete heading's generated id.
    heading_ids: std::cell::RefCell<std::collections::HashSet<String>>,
    /// Whether the last attribute entry in the body naming `sectnums` (or `numbered`) set it;
    /// `None` before any, for [`BlockMeta::sectnums`].
    sectnums: std::cell::Cell<Option<bool>>,
}

impl Converter<'_> {
    fn document(&self) -> Dom {
        let document = self.parsed.document();
        let title = document
            .header
            .as_ref()
            .filter(|header| !header.title.is_empty())
            .map(|header| {
                // acdc splits `Main: Sub` at its last `: `; the doctitle is the whole text, and a
                // title page partitions it again where it needs to.
                let mut title = self.inlines(&header.title);
                if let Some(subtitle) = &header.subtitle {
                    title.push(Inline::Text(": ".to_owned()));
                    title.extend(self.inlines(subtitle));
                }
                title
            });
        let attributes = document
            .attributes
            .iter()
            .filter_map(|(name, value)| {
                // A set attribute without a value (`:toc:`) is present with empty text.
                let value = match (value.text(), value.as_integer()) {
                    (Some(text), _) => text.to_owned(),
                    (None, Some(integer)) => integer.to_string(),
                    (None, None) => value.is_presence().then(String::new)?,
                };
                Some((name.to_owned(), value))
            })
            .collect();
        let warnings = self
            .parsed
            .warnings()
            .iter()
            .map(|warning| DomWarning {
                message: warning.kind.to_string(),
                span: warning
                    .location
                    .as_ref()
                    .map(|location| self.span_of_source_location(location)),
            })
            .collect();
        Dom {
            title,
            attributes,
            blocks: self.blocks(&document.blocks),
            warnings,
        }
    }

    // --- spans -----------------------------------------------------------------------------

    fn real_path(&self, file: Option<PathBuf>) -> PathBuf {
        match file {
            None => self.page.clone(),
            Some(file) => self
                .resolved
                .get(&file)
                .map_or(file, |(path, ..)| path.clone()),
        }
    }

    fn span(&self, location: &acdc::Location) -> SourceSpan {
        let source = self.parsed.source_location(location);
        self.span_of_source_location(&source)
    }

    fn span_of_source_location(&self, source: &acdc::SourceLocation) -> SourceSpan {
        let location = &source.location;
        let (text, read) = match &source.file {
            None => (Some(self.page_text), Some(&self.page_read)),
            Some(file) => self
                .resolved
                .get(file)
                .map_or((None, None), |(_, text, read)| {
                    (Some(&**text), Some(&**read))
                }),
        };
        let removed = read.map_or(&[][..], |read| &read.removed);
        let first = read
            .and_then(|read| {
                read.linked_include(location.start.line)
                    .map(|directive| directive.start)
                    .or_else(|| read.offset(&location.start))
            })
            .unwrap_or(location.absolute_start);
        // acdc's end is the last character; spans end after it. One in another file than the
        // start is no place in this one.
        let last = read
            .filter(|_| location.end.file == location.start.file)
            .and_then(|read| {
                read.linked_include(location.end.line)
                    .map(|directive| directive.end - 1)
                    .or_else(|| read.offset(&location.end))
            })
            .unwrap_or(location.absolute_end);
        let start = original_offset(removed, first, false);
        let last = original_offset(removed, last.max(first), true);
        let end = text
            .and_then(|text| text.get(last..))
            .and_then(|rest| rest.chars().next())
            .map_or(last, |character| last + character.len_utf8());
        SourceSpan {
            path: self.real_path(source.file.clone()),
            range: SourceRange::new(start, end),
            line: location.start.line,
            include_chain: location
                .start
                .file
                .as_ref()
                .map(|chain| chain.iter().map(|file| shown_target(file)).collect())
                .unwrap_or_default(),
        }
    }

    fn meta(
        &self,
        location: &acdc::Location,
        metadata: Option<&acdc::BlockMetadata<'_>>,
        title: &[acdc::InlineNode<'_>],
    ) -> BlockMeta {
        let mut meta = BlockMeta {
            span: self.span(location),
            title: self.inlines(title),
            ..BlockMeta::default()
        };
        if let Some(metadata) = metadata {
            // `[#id]` or `[[id]]`: the parser's rule for a block's own id, with no title to
            // generate one from.
            let id = acdc::Section::generate_id_string(metadata, &[]);
            meta.id = (!id.is_empty()).then_some(id);
            meta.roles = metadata
                .roles
                .iter()
                .map(|role| (*role).to_owned())
                .collect();
            meta.style = metadata.style.map(str::to_owned);
            meta.options = metadata
                .options
                .iter()
                .map(|option| (*option).to_owned())
                .collect();
            meta.attributes = metadata
                .attributes
                .iter()
                .filter_map(|(name, value)| match value {
                    acdc::AttributeValue::String(value) => {
                        Some((name.to_string(), value.to_string()))
                    }
                    acdc::AttributeValue::Bool(true) => Some((name.to_string(), String::new())),
                    _ => None,
                })
                .collect();
            // acdc reads `subs` into the block's substitutions, not its attributes.
            if let Some(subs) = &metadata.substitutions {
                meta.attributes
                    .insert("subs".to_owned(), written_subs(subs));
            }
        }
        meta
    }

    /// The source text a location covers, in the page or an included file.
    fn source_text(&self, location: &acdc::Location) -> String {
        let source = self.parsed.source_location(location);
        let range = self.span_of_source_location(&source).range;
        let text = match &source.file {
            None => self.page_text,
            Some(file) => self.resolved.get(file).map_or("", |(_, text, ..)| &**text),
        };
        // As acdc read it, with `\n` line ends.
        text.get(range.start..range.end)
            .unwrap_or("")
            .replace("\r\n", "\n")
    }

    // --- blocks ----------------------------------------------------------------------------

    fn blocks(&self, blocks: &[acdc::Block<'_>]) -> Vec<Block> {
        blocks
            .iter()
            .filter_map(|block| self.block(block))
            .collect()
    }

    fn block(&self, block: &acdc::Block<'_>) -> Option<Block> {
        Some(match block {
            acdc::Block::Section(section) => {
                let mut meta = self.meta(&section.location, Some(&section.metadata), &[]);
                let id = section.id().into_owned();
                self.heading_ids.borrow_mut().insert(id.clone());
                meta.id = Some(id);
                meta.sectnums = self.sectnums.get();
                Block {
                    meta,
                    kind: BlockKind::Section {
                        level: section.level,
                        title: self.inlines(&section.title),
                        blocks: self.blocks(&section.content),
                    },
                }
            }
            acdc::Block::DiscreteHeader(heading) => {
                let mut meta = self.meta(&heading.location, Some(&heading.metadata), &[]);
                meta.id = Some(self.discrete_heading_id(heading, meta.id.is_some()));
                Block {
                    meta,
                    kind: BlockKind::Heading {
                        level: heading.level,
                        title: self.inlines(&heading.title),
                    },
                }
            }
            acdc::Block::Paragraph(paragraph) => self.paragraph(paragraph),
            acdc::Block::Admonition(admonition) => Block {
                meta: self.meta(
                    &admonition.location,
                    Some(&admonition.metadata),
                    &admonition.title,
                ),
                kind: BlockKind::Admonition {
                    kind: match admonition.variant {
                        acdc::AdmonitionVariant::Note => AdmonitionKind::Note,
                        acdc::AdmonitionVariant::Tip => AdmonitionKind::Tip,
                        acdc::AdmonitionVariant::Important => AdmonitionKind::Important,
                        acdc::AdmonitionVariant::Caution => AdmonitionKind::Caution,
                        acdc::AdmonitionVariant::Warning => AdmonitionKind::Warning,
                    },
                    blocks: self.blocks(&admonition.blocks),
                },
            },
            acdc::Block::UnorderedList(list) => {
                let checklist = list.items.iter().any(|item| item.checked.is_some());
                Block {
                    meta: self.meta(&list.location, Some(&list.metadata), &list.title),
                    kind: BlockKind::List {
                        kind: if checklist {
                            ListKind::Checklist
                        } else {
                            ListKind::Unordered
                        },
                        items: self.list_items(&list.items),
                    },
                }
            }
            acdc::Block::OrderedList(list) => Block {
                meta: self.meta(&list.location, Some(&list.metadata), &list.title),
                kind: BlockKind::List {
                    kind: ListKind::Ordered,
                    items: self.list_items(&list.items),
                },
            },
            acdc::Block::DescriptionList(list) => Block {
                meta: self.meta(&list.location, Some(&list.metadata), &list.title),
                kind: BlockKind::DescriptionList {
                    items: list
                        .items
                        .iter()
                        .map(|item| DescriptionItem {
                            span: self.span(&item.location),
                            term: self.inlines(&item.term),
                            content: self.prose(&item.principal_text),
                            blocks: self.blocks(&item.description),
                        })
                        .collect(),
                },
            },
            acdc::Block::CalloutList(list) => Block {
                meta: self.meta(&list.location, Some(&list.metadata), &list.title),
                kind: BlockKind::CalloutList {
                    items: list
                        .items
                        .iter()
                        .map(|item| CalloutItem {
                            span: self.span(&item.location),
                            number: item.callout.number,
                            content: self.prose(&item.principal),
                            blocks: self.blocks(&item.blocks),
                        })
                        .collect(),
                },
            },
            acdc::Block::DelimitedBlock(delimited)
                if matches!(
                    delimited.inner,
                    acdc::DelimitedBlockType::DelimitedComment(_)
                ) =>
            {
                return None;
            }
            acdc::Block::DelimitedBlock(delimited) => self.delimited(delimited),
            acdc::Block::Image(image) => Block {
                meta: self.meta(&image.location, Some(&image.metadata), &image.title),
                kind: image_kind(&image.source, &image.metadata),
            },
            acdc::Block::Audio(audio) => Block {
                meta: self.meta(&audio.location, Some(&audio.metadata), &audio.title),
                kind: BlockKind::Media {
                    kind: MediaKind::Audio,
                    targets: vec![audio.source.to_string()],
                },
            },
            acdc::Block::Video(video) => Block {
                meta: self.meta(&video.location, Some(&video.metadata), &video.title),
                kind: BlockKind::Media {
                    kind: MediaKind::Video,
                    targets: video.sources.iter().map(ToString::to_string).collect(),
                },
            },
            acdc::Block::ThematicBreak(rule) => Block {
                meta: self.meta(&rule.location, None, &rule.title),
                kind: BlockKind::ThematicBreak,
            },
            acdc::Block::PageBreak(page_break) => Block {
                meta: self.meta(
                    &page_break.location,
                    Some(&page_break.metadata),
                    &page_break.title,
                ),
                kind: BlockKind::PageBreak,
            },
            acdc::Block::TableOfContents(toc) => Block {
                meta: self.meta(&toc.location, Some(&toc.metadata), &[]),
                kind: BlockKind::Toc,
            },
            // Attribute entries and comments produce no output; an entry for `sectnums` numbers
            // the sections after it, or not.
            acdc::Block::DocumentAttribute(entry) => {
                if matches!(entry.name.as_ref(), "sectnums" | "numbered") {
                    self.sectnums.set(Some(matches!(
                        entry.assignment(),
                        acdc::DocumentAttributeAssignment::Set(_)
                    )));
                }
                return None;
            }
            acdc::Block::Comment(_) => return None,
            other => Block {
                meta: self.meta(other.location(), None, &[]),
                kind: BlockKind::Unsupported {
                    name: "block".to_owned(),
                    source: self.source_text(other.location()),
                },
            },
        })
    }

    fn list_items(&self, items: &[acdc::ListItem<'_>]) -> Vec<ListItem> {
        items
            .iter()
            .map(|item| ListItem {
                span: self.span(&item.location),
                checked: item
                    .checked
                    .as_ref()
                    .map(|checked| matches!(checked, acdc::ListItemCheckedStatus::Checked)),
                content: self.prose(&item.principal),
                blocks: self.blocks(&item.blocks),
            })
            .collect()
    }

    /// A paragraph, or the block its style makes it: `[NOTE]`, `[source]`, `[quote]`, ….
    /// A discrete heading's id: its own, else one from its title numbered as Asciidoctor numbers
    /// a repeated one (`_title_2`), which the parser does only for sections.
    fn discrete_heading_id(&self, heading: &acdc::DiscreteHeader<'_>, explicit: bool) -> String {
        let id = acdc::Section::generate_id_string(&heading.metadata, &heading.title);
        let mut ids = self.heading_ids.borrow_mut();
        if explicit || ids.insert(id.clone()) {
            return id;
        }
        let mut number = 2;
        loop {
            let numbered = format!("{id}_{number}");
            if ids.insert(numbered.clone()) {
                return numbered;
            }
            number += 1;
        }
    }

    fn paragraph(&self, paragraph: &acdc::Paragraph<'_>) -> Block {
        let meta = self.meta(
            &paragraph.location,
            Some(&paragraph.metadata),
            &paragraph.title,
        );
        let style = paragraph.metadata.style.unwrap_or("");
        let kind = if let Some(kind) = AdmonitionKind::from_style(style) {
            BlockKind::Admonition {
                kind,
                blocks: vec![Block {
                    meta: BlockMeta {
                        span: meta.span.clone(),
                        ..BlockMeta::default()
                    },
                    kind: BlockKind::Paragraph {
                        inlines: self.prose(&paragraph.content),
                    },
                }],
            }
        } else if style == "source" || style == "listing" {
            let (text, callouts) = self.verbatim_text(&paragraph.content);
            BlockKind::Listing {
                language: source_language(&paragraph.metadata),
                text,
                callouts,
            }
        } else if style == "literal" {
            BlockKind::Literal {
                text: self.verbatim_text(&paragraph.content).0,
            }
        } else if style == "verse" {
            BlockKind::Verse {
                attribution: attribution(&paragraph.metadata),
                citation: citation(&paragraph.metadata),
                text: self.verbatim_text(&paragraph.content).0,
            }
        } else if style == "quote" {
            BlockKind::Quote {
                attribution: attribution(&paragraph.metadata),
                citation: citation(&paragraph.metadata),
                blocks: vec![Block {
                    meta: BlockMeta {
                        span: meta.span.clone(),
                        ..BlockMeta::default()
                    },
                    kind: BlockKind::Paragraph {
                        inlines: self.prose(&paragraph.content),
                    },
                }],
            }
        } else if DIAGRAM_STYLES.contains(&style) {
            BlockKind::Diagram {
                kind: style.to_owned(),
                source: self.verbatim_text(&paragraph.content).0,
            }
        } else if style == "stem" || style == "latexmath" || style == "asciimath" {
            BlockKind::Stem {
                latex: self.stem_is_latex(style),
                source: self.verbatim_text(&paragraph.content).0,
            }
        } else if style == "pass" {
            BlockKind::Passthrough {
                content: self.verbatim_text(&paragraph.content).0,
            }
        } else if let Some(image) = style
            .is_empty()
            .then(|| block_image_macro(&self.source_text(&paragraph.location)))
            .flatten()
        {
            image
        } else {
            BlockKind::Paragraph {
                inlines: self.prose(&paragraph.content),
            }
        };
        Block { meta, kind }
    }

    fn delimited(&self, delimited: &acdc::DelimitedBlock<'_>) -> Block {
        let meta = self.meta(
            &delimited.location,
            Some(&delimited.metadata),
            &delimited.title,
        );
        let style = delimited.metadata.style.unwrap_or("");
        let kind = match &delimited.inner {
            acdc::DelimitedBlockType::DelimitedListing(content)
            | acdc::DelimitedBlockType::DelimitedLiteral(content)
                if DIAGRAM_STYLES.contains(&style) =>
            {
                BlockKind::Diagram {
                    kind: style.to_owned(),
                    source: self.verbatim_text(content).0,
                }
            }
            acdc::DelimitedBlockType::DelimitedListing(content) => {
                let (text, callouts) = self.verbatim_text(content);
                BlockKind::Listing {
                    language: source_language(&delimited.metadata),
                    text,
                    callouts,
                }
            }
            acdc::DelimitedBlockType::DelimitedLiteral(content) => BlockKind::Literal {
                text: self.verbatim_text(content).0,
            },
            acdc::DelimitedBlockType::DelimitedExample(blocks) => {
                match AdmonitionKind::from_style(style) {
                    Some(kind) => BlockKind::Admonition {
                        kind,
                        blocks: self.blocks(blocks),
                    },
                    None => BlockKind::Example {
                        blocks: self.blocks(blocks),
                    },
                }
            }
            acdc::DelimitedBlockType::DelimitedOpen(blocks) => {
                match AdmonitionKind::from_style(style) {
                    Some(kind) => BlockKind::Admonition {
                        kind,
                        blocks: self.blocks(blocks),
                    },
                    None => BlockKind::Open {
                        blocks: self.blocks(blocks),
                    },
                }
            }
            acdc::DelimitedBlockType::DelimitedSidebar(blocks) => BlockKind::Sidebar {
                blocks: self.blocks(blocks),
            },
            acdc::DelimitedBlockType::DelimitedQuote(blocks) => BlockKind::Quote {
                attribution: attribution(&delimited.metadata),
                citation: citation(&delimited.metadata),
                blocks: self.blocks(blocks),
            },
            acdc::DelimitedBlockType::DelimitedVerse(content) => BlockKind::Verse {
                attribution: attribution(&delimited.metadata),
                citation: citation(&delimited.metadata),
                text: self.verbatim_text(content).0,
            },
            // `[latexmath]` and `[asciimath]` passthrough blocks are STEM, as `[stem]` ones are.
            acdc::DelimitedBlockType::DelimitedPass(content)
                if matches!(style, "stem" | "latexmath" | "asciimath") =>
            {
                BlockKind::Stem {
                    latex: self.stem_is_latex(style),
                    source: self.verbatim_text(content).0,
                }
            }
            acdc::DelimitedBlockType::DelimitedPass(content) => BlockKind::Passthrough {
                content: self.verbatim_text(content).0,
            },
            acdc::DelimitedBlockType::DelimitedStem(stem) => BlockKind::Stem {
                latex: self.stem_is_latex(style),
                source: stem.content.to_owned(),
            },
            acdc::DelimitedBlockType::DelimitedTable(table) => self.table(table),
            _ => BlockKind::Unsupported {
                name: delimited.delimiter.to_owned(),
                source: self.source_text(&delimited.location),
            },
        };
        Block { meta, kind }
    }

    fn table(&self, table: &acdc::Table<'_>) -> BlockKind {
        let row = |row: &acdc::TableRow<'_>| Row {
            cells: row
                .columns
                .iter()
                .map(|cell| Cell {
                    blocks: self.blocks(&cell.content),
                    colspan: cell.colspan.max(1),
                    rowspan: cell.rowspan.max(1),
                    align: cell.halign.as_ref().map(align),
                    valign: cell.valign.as_ref().map(valign),
                    style: cell.style.as_ref().map(cell_style),
                })
                .collect(),
        };
        BlockKind::Table {
            columns: table
                .columns
                .iter()
                .map(|column| Column {
                    width: match column.width {
                        acdc::ColumnWidth::Proportional(width) => ColumnWidth::Proportional(width),
                        acdc::ColumnWidth::Percentage(width) => ColumnWidth::Percentage(width),
                        _ => ColumnWidth::Auto,
                    },
                    align: align(&column.halign),
                    valign: valign(&column.valign),
                    style: cell_style(&column.style),
                })
                .collect(),
            header: table.header.as_ref().map(row),
            rows: table.rows.iter().map(row).collect(),
            footer: table.footer.as_ref().map(row),
        }
    }

    /// The text of a verbatim block, and its callout markers by line.
    fn verbatim_text(&self, nodes: &[acdc::InlineNode<'_>]) -> (String, Vec<Callout>) {
        let outer = self.verbatim.replace(true);
        let converted = self.verbatim_text_inner(nodes);
        self.verbatim.set(outer);
        converted
    }

    fn verbatim_text_inner(&self, nodes: &[acdc::InlineNode<'_>]) -> (String, Vec<Callout>) {
        let mut text = String::new();
        let mut callouts = Vec::new();
        for node in nodes {
            if let acdc::InlineNode::CalloutRef(callout) = node {
                // The marker ends its line; drop the space written before it and, as
                // Asciidoctor does, a line comment that only introduces it.
                while text.ends_with(' ') {
                    text.pop();
                }
                for comment in ["//", "#", "--", ";;"] {
                    if let Some(rest) = text.strip_suffix(comment) {
                        if rest.is_empty() || rest.ends_with([' ', '\t', '\n']) {
                            text.truncate(rest.trim_end_matches([' ', '\t']).len());
                            break;
                        }
                    }
                }
                callouts.push(Callout {
                    line: text.matches('\n').count(),
                    number: callout.number,
                });
            } else {
                text.push_str(&Inline::plain_text(&self.inline(node)));
            }
        }
        (text, callouts)
    }

    // --- inlines ---------------------------------------------------------------------------

    fn inlines(&self, nodes: &[acdc::InlineNode<'_>]) -> Vec<Inline> {
        // Runs of text, each marked with whether it may hold an image macro acdc left as
        // text. Passthrough, escaped and verbatim text never does: `+image:ROOT:x.svg[]+`
        // writes the macro out.
        let mut runs: Vec<(Inline, bool)> = Vec::new();
        for node in nodes {
            let scanned = matches!(node, acdc::InlineNode::PlainText(text)
                if !text.escaped && !self.verbatim.get());
            for inline in self.inline(node) {
                if let (Inline::Text(next), Some((Inline::Text(previous), previous_scanned))) =
                    (&inline, runs.last_mut())
                {
                    if *previous_scanned == scanned {
                        previous.push_str(next);
                        continue;
                    }
                }
                runs.push((inline, scanned));
            }
        }
        let mut out: Vec<Inline> = Vec::new();
        for (run, scanned) in runs {
            let pieces = if scanned {
                split_inline_images(run)
            } else {
                vec![run]
            };
            for inline in pieces {
                // Adjacent text runs merge, so renderers see words, not fragments.
                if let (Inline::Text(next), Some(Inline::Text(previous))) =
                    (&inline, out.last_mut())
                {
                    previous.push_str(next);
                } else {
                    out.push(inline);
                }
            }
        }
        out
    }

    /// Whether STEM of `style` is LaTeX: `latexmath` and `asciimath` name their notation, and
    /// `stem` takes the document's `:stem:`, AsciiMath unless that is `latexmath` (or `tex`).
    fn stem_is_latex(&self, style: &str) -> bool {
        match style {
            "latexmath" => true,
            "asciimath" => false,
            _ => self
                .parsed
                .document()
                .attributes
                .get("stem")
                .and_then(|value| value.text())
                .is_some_and(|value| matches!(value.trim(), "latexmath" | "tex")),
        }
    }

    /// The text of a paragraph, list item or callout: as [`Self::inlines`], less its line comments.
    fn prose(&self, nodes: &[acdc::InlineNode<'_>]) -> Vec<Inline> {
        drop_line_comments(self.inlines(nodes))
    }

    fn inline(&self, node: &acdc::InlineNode<'_>) -> Vec<Inline> {
        let wrap = |roles: Option<&str>, content: Vec<Inline>, make: fn(Vec<Inline>) -> Inline| {
            let inner = make(content);
            match roles {
                Some(role) if !role.is_empty() => vec![Inline::Span {
                    roles: role
                        .split('.')
                        .filter(|r| !r.is_empty())
                        .map(str::to_owned)
                        .collect(),
                    content: vec![inner],
                }],
                _ => vec![inner],
            }
        };
        match node {
            acdc::InlineNode::PlainText(text) if text.escaped || self.verbatim.get() => {
                vec![Inline::Text(text.content.to_owned())]
            }
            acdc::InlineNode::PlainText(text) => {
                vec![Inline::Text(crate::replacements::replace(text.content))]
            }
            acdc::InlineNode::RawText(text) => vec![Inline::Text(text.content.to_owned())],
            acdc::InlineNode::VerbatimText(text) => vec![Inline::Text(text.content.to_owned())],
            acdc::InlineNode::BoldText(bold) => {
                wrap(bold.role, self.inlines(&bold.content), Inline::Bold)
            }
            acdc::InlineNode::ItalicText(italic) => {
                wrap(italic.role, self.inlines(&italic.content), Inline::Italic)
            }
            acdc::InlineNode::MonospaceText(mono) => {
                wrap(mono.role, self.inlines(&mono.content), Inline::Monospace)
            }
            acdc::InlineNode::HighlightText(highlight) => match highlight.role {
                // `[.role]#text#` is a span carrying the role, not a mark.
                Some(role) if !role.is_empty() => vec![Inline::Span {
                    roles: role
                        .split('.')
                        .filter(|r| !r.is_empty())
                        .map(str::to_owned)
                        .collect(),
                    content: self.inlines(&highlight.content),
                }],
                _ => vec![Inline::Highlight(self.inlines(&highlight.content))],
            },
            acdc::InlineNode::SubscriptText(sub) => {
                wrap(sub.role, self.inlines(&sub.content), Inline::Subscript)
            }
            acdc::InlineNode::SuperscriptText(sup) => {
                wrap(sup.role, self.inlines(&sup.content), Inline::Superscript)
            }
            acdc::InlineNode::CurvedQuotationText(quoted) => {
                let mut out = vec![Inline::Text("\u{201c}".to_owned())];
                out.extend(self.inlines(&quoted.content));
                out.push(Inline::Text("\u{201d}".to_owned()));
                out
            }
            acdc::InlineNode::CurvedApostropheText(quoted) => {
                let mut out = vec![Inline::Text("\u{2018}".to_owned())];
                out.extend(self.inlines(&quoted.content));
                out.push(Inline::Text("\u{2019}".to_owned()));
                out
            }
            acdc::InlineNode::StandaloneCurvedApostrophe(_) => {
                vec![Inline::Text("\u{2019}".to_owned())]
            }
            acdc::InlineNode::LineBreak(_) => vec![Inline::LineBreak],
            acdc::InlineNode::InlineAnchor(anchor) => vec![Inline::Anchor {
                id: anchor.id.to_owned(),
            }],
            acdc::InlineNode::CalloutRef(callout) => {
                vec![Inline::Text(format!("({})", callout.number))]
            }
            acdc::InlineNode::Macro(inline_macro) => self.inline_macro(inline_macro),
            _ => Vec::new(),
        }
    }

    fn inline_macro(&self, inline_macro: &acdc::InlineMacro<'_>) -> Vec<Inline> {
        vec![match inline_macro {
            acdc::InlineMacro::Footnote(footnote) => Inline::Footnote {
                id: footnote.id.map(str::to_owned),
                number: footnote.number,
                content: self.inlines(&footnote.content),
            },
            acdc::InlineMacro::Icon(icon) => Inline::Icon {
                name: icon.target.to_string(),
            },
            acdc::InlineMacro::Image(image) => Inline::Image {
                target: image.source.to_string(),
                alt: image
                    .metadata
                    .attributes
                    .get_string("alt")
                    .map(|alt| alt.into_owned())
                    // acdc keeps an inline image's alt text as its title.
                    .or_else(|| Some(inline_text(&image.title)).filter(|alt| !alt.is_empty()))
                    .unwrap_or_default(),
            },
            acdc::InlineMacro::Keyboard(keyboard) => {
                Inline::Keyboard(keyboard.keys.iter().map(|key| (*key).to_owned()).collect())
            }
            acdc::InlineMacro::Button(button) => Inline::Button(button.label.to_owned()),
            acdc::InlineMacro::Menu(menu) => Inline::Menu(
                std::iter::once(menu.target)
                    .chain(menu.items.iter().copied())
                    .map(str::to_owned)
                    .collect(),
            ),
            acdc::InlineMacro::Url(url) => Inline::Link {
                target: url.target.to_string(),
                text: self.inlines(&url.text),
            },
            acdc::InlineMacro::Link(link) => Inline::Link {
                target: link.target.to_string(),
                text: self.inlines(&link.text),
            },
            acdc::InlineMacro::Mailto(mailto) => Inline::Link {
                target: mailto_target(&mailto.target.to_string(), mailto.subject, mailto.body),
                text: self.inlines(&mailto.text),
            },
            acdc::InlineMacro::Autolink(autolink) => Inline::Link {
                target: autolink.url.to_string(),
                text: Vec::new(),
            },
            acdc::InlineMacro::CrossReference(xref) => Inline::Xref {
                target: xref.target.to_owned(),
                text: self.inlines(&xref.text),
                span: self.span(&xref.location),
            },
            acdc::InlineMacro::Pass(pass) => {
                Inline::Passthrough(pass.text.unwrap_or("").to_owned())
            }
            acdc::InlineMacro::Stem(stem) => Inline::Stem {
                latex: matches!(stem.notation, acdc::StemNotation::Latexmath),
                source: stem.content.to_owned(),
            },
            acdc::InlineMacro::IndexTerm(term) => {
                let primary = self.inlines(term.term());
                let mut terms = vec![Inline::plain_text(&primary)];
                for level in [term.secondary(), term.tertiary()].into_iter().flatten() {
                    terms.push(Inline::plain_text(&self.inlines(level)));
                }
                Inline::IndexTerm {
                    terms,
                    visible: if term.is_visible() {
                        primary
                    } else {
                        Vec::new()
                    },
                }
            }
            _ => return Vec::new(),
        }]
    }
}

fn image_kind(source: &acdc::Source<'_>, metadata: &acdc::BlockMetadata<'_>) -> BlockKind {
    let named = |name: &str| {
        metadata
            .attributes
            .get_string(name)
            .map(|value| value.into_owned())
    };
    BlockKind::Image {
        target: source.to_string(),
        alt: named("alt")
            .or_else(|| metadata.positional_attribute(0).map(str::to_owned))
            .unwrap_or_default(),
        width: named("width").or_else(|| metadata.positional_attribute(1).map(str::to_owned)),
        height: named("height").or_else(|| metadata.positional_attribute(2).map(str::to_owned)),
    }
}

/// A block image macro acdc left as a paragraph: it rejects targets containing `:` or `$`,
/// which every Antora resource id (`ROOT:image$x.svg`) can.
fn block_image_macro(source: &str) -> Option<BlockKind> {
    let line = source.trim_end();
    let rest = line.strip_prefix("image::")?;
    if line.contains('\n') {
        return None;
    }
    let (target, attributes) = rest.strip_suffix(']')?.split_once('[')?;
    if target.is_empty() || target.contains(char::is_whitespace) {
        return None;
    }
    let mut positional = Vec::new();
    let (mut alt, mut width, mut height) = (None, None, None);
    for attribute in attributes.split(',').map(str::trim) {
        match attribute.split_once('=') {
            Some(("alt", value)) => alt = Some(value.trim_matches('"').to_owned()),
            Some(("width", value)) => width = Some(value.trim_matches('"').to_owned()),
            Some(("height", value)) => height = Some(value.trim_matches('"').to_owned()),
            Some(_) => {}
            None => positional.push(attribute.trim_matches('"').to_owned()),
        }
    }
    let mut positional = positional.into_iter();
    let alt = alt.or(positional.next()).unwrap_or_default();
    let width = width
        .or(positional.next())
        .filter(|value| !value.is_empty());
    let height = height
        .or(positional.next())
        .filter(|value| !value.is_empty());
    Some(BlockKind::Image {
        target: target.to_owned(),
        alt,
        width,
        height,
    })
}

/// Drops the comment lines acdc leaves in text. It keeps tag directives (`// end::x[]`) for
/// include filtering, and they stay in the paragraph, at times with the comment beside them.
fn drop_line_comments(inlines: Vec<Inline>) -> Vec<Inline> {
    inlines
        .into_iter()
        .filter_map(|inline| {
            let Inline::Text(text) = inline else {
                return Some(inline);
            };
            if !text.contains("\n//") {
                return Some(Inline::Text(text));
            }
            let mut lines = text.split('\n');
            let mut kept = lines.next().unwrap_or_default().to_owned();
            for line in lines.filter(|line| !is_line_comment(line)) {
                kept.push('\n');
                kept.push_str(line);
            }
            (!kept.is_empty()).then_some(Inline::Text(kept))
        })
        .collect()
}

/// A line comment as Asciidoctor reads one: `//` not followed by a third `/`.
fn is_line_comment(line: &str) -> bool {
    line.strip_prefix("//")
        .is_some_and(|rest| !rest.starts_with('/'))
}

/// Inline image macros acdc left as text because their target holds `:` or `$`.
fn split_inline_images(inline: Inline) -> Vec<Inline> {
    let Inline::Text(text) = inline else {
        return vec![inline];
    };
    let mut out = Vec::new();
    let mut rest = text.as_str();
    while let Some(start) = rest.find("image:") {
        let after = &rest[start + "image:".len()..];
        let preceded_by_word = rest[..start]
            .chars()
            .next_back()
            .is_some_and(char::is_alphanumeric);
        let parsed = after.split_once('[').and_then(|(target, tail)| {
            let (attributes, tail) = tail.split_once(']')?;
            let antora = target.contains([':', '$']);
            (antora
                && !preceded_by_word
                && !target.is_empty()
                && !target.starts_with(':')
                && !target.contains(char::is_whitespace))
            .then_some((target, attributes, tail))
        });
        let Some((target, attributes, tail)) = parsed else {
            let skip = start + "image:".len();
            out.push(Inline::Text(rest[..skip].to_owned()));
            rest = &rest[skip..];
            continue;
        };
        if start > 0 {
            out.push(Inline::Text(rest[..start].to_owned()));
        }
        let alt = attributes
            .split(',')
            .map(str::trim)
            .find_map(|attribute| attribute.strip_prefix("alt="))
            .or_else(|| {
                attributes
                    .split(',')
                    .next()
                    .filter(|first| !first.contains('='))
            })
            .unwrap_or("")
            .trim()
            .trim_matches('"');
        out.push(Inline::Image {
            target: target.to_owned(),
            alt: alt.to_owned(),
        });
        rest = tail;
    }
    if !rest.is_empty() {
        out.push(Inline::Text(rest.to_owned()));
    }
    // Rejoin text the scan split without finding an image.
    let mut merged: Vec<Inline> = Vec::new();
    for inline in out {
        if let (Inline::Text(next), Some(Inline::Text(previous))) = (&inline, merged.last_mut()) {
            previous.push_str(next);
        } else {
            merged.push(inline);
        }
    }
    merged
}

fn source_language(metadata: &acdc::BlockMetadata<'_>) -> Option<String> {
    metadata
        .attributes
        .get_string("language")
        .map(|language| language.into_owned())
        .or_else(|| {
            // `[source,rust]`: the language is the second positional attribute.
            (metadata.style == Some("source"))
                .then(|| metadata.positional_attribute(1))
                .flatten()
                .map(str::to_owned)
        })
        .filter(|language| !language.is_empty())
}

fn inline_text(nodes: &[acdc::InlineNode<'_>]) -> String {
    nodes
        .iter()
        .map(|node| match node {
            acdc::InlineNode::PlainText(text) => text.content,
            acdc::InlineNode::RawText(text) => text.content,
            acdc::InlineNode::VerbatimText(text) => text.content,
            _ => "",
        })
        .collect()
}

fn attribution(metadata: &acdc::BlockMetadata<'_>) -> Option<String> {
    metadata
        .attribution
        .as_ref()
        .map(|attribution| inline_text(attribution))
        .filter(|text| !text.is_empty())
}

fn citation(metadata: &acdc::BlockMetadata<'_>) -> Option<String> {
    metadata
        .citetitle
        .as_ref()
        .map(|cite| inline_text(cite))
        .filter(|text| !text.is_empty())
}

fn align(halign: &acdc::HorizontalAlignment) -> Align {
    match halign {
        acdc::HorizontalAlignment::Left => Align::Start,
        acdc::HorizontalAlignment::Center => Align::Centre,
        acdc::HorizontalAlignment::Right => Align::End,
    }
}

fn valign(valign: &acdc::VerticalAlignment) -> VAlign {
    match valign {
        acdc::VerticalAlignment::Top => VAlign::Top,
        acdc::VerticalAlignment::Middle => VAlign::Middle,
        acdc::VerticalAlignment::Bottom => VAlign::Bottom,
    }
}

fn cell_style(style: &acdc::ColumnStyle) -> CellStyle {
    match style {
        acdc::ColumnStyle::AsciiDoc => CellStyle::AsciiDoc,
        acdc::ColumnStyle::Default => CellStyle::Default,
        acdc::ColumnStyle::Emphasis => CellStyle::Emphasis,
        acdc::ColumnStyle::Header => CellStyle::Header,
        acdc::ColumnStyle::Literal => CellStyle::Literal,
        acdc::ColumnStyle::Monospace => CellStyle::Monospace,
        acdc::ColumnStyle::Strong => CellStyle::Strong,
        _ => CellStyle::Default,
    }
}

/// A mail link's destination: the address, which the parser may or may not give with its scheme,
/// with the macro's subject and body encoded as Asciidoctor encodes them.
fn mailto_target(address: &str, subject: Option<&str>, body: Option<&str>) -> String {
    let address = address.strip_prefix("mailto:").unwrap_or(address);
    let fields: Vec<String> = [("subject", subject), ("body", body)]
        .into_iter()
        .filter_map(|(name, value)| {
            let value = value.filter(|value| !value.trim().is_empty())?;
            Some(format!("{name}={}", encode_uri_component(value.trim())))
        })
        .collect();
    if fields.is_empty() {
        format!("mailto:{address}")
    } else {
        format!("mailto:{address}?{}", fields.join("&"))
    }
}

fn encode_uri_component(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}
