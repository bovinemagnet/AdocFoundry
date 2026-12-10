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

`vendor/acdc-parser` is acdc-parser 0.11.0 (MIT, its licence alongside, from the release's commit `80fb68d`) with one change, substituted through `[patch.crates-io]` in the workspace and in `fuzz/`:

- `src/grammar/inline_preprocessor/peg.rs`: `monospace_pattern` returns the width of the delimiters it matched, and `monospace` uses it.

The change is AdocFoundry's own; upstream's `main` had the same fault on 2026-12-10, reported as nlopes/acdc#569. `unpaired_backticks_in_a_block_with_attributes_are_kept` in `adoc-dom` holds the result to Asciidoctor's. Remove the patch once an acdc-parser release passes that test, and move to that release.
