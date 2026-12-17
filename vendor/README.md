# Vendored stand-ins

## `evalexpr`

acdc-parser (the `adoc-dom` parser) depends on `evalexpr = "13"`, but `evalexpr` 12 and later are licensed AGPL-3.0-only, which AdocFoundry's permissive-only licence policy does not allow. acdc-parser uses exactly two functions from it, `eval_float` and `eval_int`, to evaluate arithmetic operands of `ifeval::[]` conditions.

`vendor/evalexpr` is AdocFoundry's own Apache-2.0 implementation of those two functions (numbers, `+ - * / %`, unary minus and parentheses), substituted for the crates.io package through `[patch.crates-io]` in the workspace `Cargo.toml`. It contains no code from the original crate. Remove the patch if acdc-parser drops the dependency or a permissively licensed release appears.

## `comemo`

Typst memoises its work through `comemo` 0.5.1, in process-wide caches. `adoc-pdf` empties them after each export with `comemo::evict(0)` (the live PDF preview keeps what its last 10 compiles used, `evict(10)`), but comemo keeps the memory those caches grew to: the call trees' slabs and maps, and the accelerator tables, which it clears but does not free. After exporting a 2,000-page book a long-running process (the app) kept about 15 GB allocated, reused by the next export but never returned.

`vendor/comemo` is comemo 0.5.1 (MIT OR Apache-2.0, its licences alongside) with two changes, substituted through `[patch.crates-io]`:

- `src/tree.rs`: `CallTree::retain` starts the tree afresh when no outputs are left, as nothing in it can be reached.
- `src/accelerate.rs`: `evict` drops the accelerators instead of clearing them. The eviction already moves the offset past every live ID, so none could be reached again.

comemo's own tests pass with both. After a 709-page book the memory still allocated fell from 4.5 GB to 60 MB, what parsing alone leaves. Remove the patch when a comemo release that Typst uses frees evicted memory, and update it with Typst's comemo version until then.

## `notify`

The engine's file watcher is `notify` 9.0.0. On macOS, 9.0.0 starts its first FSEvents stream from the current event ID rather than from now (upstream's #1033, so that a stream rebuilt for a new watch loses no events). FSEvents is then slow to report changes made just after the first watch: upstream measured a median of 136 ms on an idle machine and 356 ms on a busy one, against a few milliseconds before. The engine saw such a change after a workspace had settled, and CI's macOS tests counted one repository discovery too many (`typing_does_not_reopen_the_repository`) and once one audit build too many (`run_audit_builds_the_audit_then_builds_it_again`), most likely for the same reason.

`vendor/notify` is notify 9.0.0 (CC0-1.0, its licence alongside) with upstream's fix applied unchanged to `src/fsevent.rs` (notify-rs/notify#1120, commit `ba202f0`), substituted through `[patch.crates-io]` in the workspace and in `fuzz/`. A stream with nothing to resume from starts from now again; one that replaces another still resumes from an event ID. Its tests are in `src/fsevent.rs` (`cargo test --lib --manifest-path vendor/notify/Cargo.toml fsevent`, on macOS).

On a Mac, `typing_does_not_reopen_the_repository` failed 6 times in 25 on notify 9.0.0 and passed 58 times in 58 with the fix. The audit test did not fail locally on either. Remove the patch once a notify release after 9.0.0 carries the fix, and move to that release.

## `acdc-parser`

`adoc-dom` parses pages with `acdc-parser` 0.11.0. Where a block substitutes attributes before quotes (`[subs=attributes]`) and its text holds a `{` or a `+`, acdc first looks for code in backticks, which it handles on its own. It took the width of the code's delimiters from the text: two if that began with two backticks, otherwise one. Code in single backticks may itself begin with a backtick, so it was sometimes wrong:

- three backticks in a row, with none to close them, are one backtick in single backticks. With a width of two there was less than nothing between the delimiters, and acdc panicked, so the page was shown as its source;
- two backticks, `ab` and one backtick lost the `b`, with no warning.

`vendor/acdc-parser` is acdc-parser 0.11.0 (MIT, its licence alongside, from the release's commit `80fb68d`) with four changes, substituted through `[patch.crates-io]` in the workspace and in `fuzz/`. The first is for those backticks:

- `src/grammar/inline_preprocessor/peg.rs`: `monospace_pattern` returns the width of the delimiters it matched, and `monospace` uses it.

The change is AdocFoundry's own; upstream's `main` had the same fault on 2026-12-10, reported as nlopes/acdc#569. `unpaired_backticks_in_a_block_with_attributes_are_kept` in `adoc-dom` holds the result to Asciidoctor's.

The second limits nesting. acdc calls itself for each block in a block, list in a list, table cell and piece of marked, linked or footnoted text, with no limit. Each level takes 7 to 13 KB of stack in a release build, so a worker's 2 MB ran out at about 165 nested lists, or 85 lists and blocks in turn, and the 1 MB of a Windows program's main thread at half that. A stack overflow ends the process: nothing can catch it.

- `src/grammar/state.rs`: `ParserState` counts the levels, for a whole page with its includes, and remembers where it first went past `MAX_NESTING`, which keeps a page under 1 MB. A block, list, link or footnote counts as two and marked text, which takes less, as one, so about 60 levels of the first are read, and the 200 marks in a row that `adoc-dom` allows. It has to remember, since the grammar recovers from many failures by leaving the content out.
- `src/grammar/document/peg.rs` and `src/grammar/inlines/peg.rs`: the rules the grammar reaches itself through count a level around their content; `inline_processing.rs` and `inlines/text.rs` count links and footnotes as two.
- `src/lib.rs`: a page that went past the limit is an error that names the line, and the file if it is an included one, whatever else the parse gave. `adoc-dom` then shows the page as its source.

This one is AdocFoundry's own too; the overflow is reported as nlopes/acdc#570. Output is unchanged for every page within the limit. `a_page_nested_too_deeply_is_shown_as_source` in `adoc-dom` covers it.

The third is where acdc looks in the text of a Markdown-style quote (`> `) or a table cell. It takes the `> `, or the backslash of `\|`, out before it reads the text, but goes on counting offsets as if that were still the page's, so they are short by what was taken out. It then read the page at those offsets:

- for the source of an attribute reference, whose text it needs only for some `subs`, but always cut out. Beside a character of several bytes the cut could fall inside it, and acdc panicked, so the page was shown as its source: `> “{v}”`, `> a – {v}`;
- for the character before an escaped `\++` or `\+++`, which decides whether single pluses still quote the text: the same panic (`> —\++ ++`), or pluses lost with no warning (`> ab\++ ++`). A block image's address had this too, its offsets counting from its own start.

It also rounded the start of each text back to a whole character of the page, which put attribute values a byte or more from where they were, so that marks round one were shown as text.

- `src/grammar/inline_preprocessor.rs` and its `peg.rs`: `ProcessedContent` carries the text it was made from and the offset that text's first byte counts as (`source`, `source_start`), and the rule for an escape gives its place in that text.
- `src/grammar/inline_processing.rs` and `location_mapping.rs` read that text and count from that offset, not the page and the rounded start.

This is AdocFoundry's own as well, and not reported upstream yet. The places blocks in such a quote are given are still short, as before. `an_attribute_in_a_quote_or_cell_is_read_beside_any_character`, `marks_round_an_attribute_are_kept_in_every_paragraph_of_a_quote`, `an_escaped_passthrough_in_a_quote_is_read_by_the_character_before_it` and `an_escaped_passthrough_in_an_image_address_is_read_after_any_text` in `adoc-dom` cover it.

The fourth is the path of a bare URL (an autolink such as `http://example.com/x`). Each `(` in it could open a nested group or stand alone, and with no `)` to close them acdc tried both readings at every one, so the time doubled with each `(`: about 30 after a URL took minutes, and the preview, visual editor or export of the page never finished. Each nested group also took a level of the stack. The fuzzer's `parse_dom` target found it as a timeout.

- `src/grammar/inlines/bare_urls.rs`: `bare_url_path_end` scans the rest of the path once, counting the `(` still open, so a `)` stays in the URL only when it closes an earlier `(`, as before.
- `src/grammar/inlines/peg.rs`: `bare_url_path` calls it through a custom rule, in place of `bare_url_paren_group` and the rules only it used. The document grammar's copy of the old rules, which nothing calls, is left as it was.

This one is upstream's, not AdocFoundry's: nlopes/acdc#581, merged on 2026-12-12 after 0.11.0 and not yet released, backported without its unit tests and with a comment saying where it came from. `a_bare_url_before_unclosed_parentheses_is_read_at_once` and `a_bare_url_keeps_only_the_parentheses_it_opens` in `adoc-dom` cover it, the second holding the URLs' ends to what 0.11.0 gave.

Remove the patch once an acdc-parser release passes the tests for all four, and move to that release.
