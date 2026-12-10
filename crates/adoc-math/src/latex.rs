//! LaTeX to Typst maths through `mitex`, with the few constructs it writes as code or as calls
//! that need its own Typst package turned into plain maths: `\text{…}` becomes a string,
//! `\sqrt[n]{…}` a `root`, and `\operatorname{…}` an `op`.

use mitex_parser::{
    spec::ContextFeature,
    syntax::{SyntaxKind, SyntaxNode},
};
use mitex_spec_gen::DEFAULT_SPEC;

use crate::MathError;

/// `source` as Typst maths.
pub fn convert(source: &str) -> Result<String, MathError> {
    check_arguments(source)?;
    let converted = mitex::convert_math(source, None).map_err(MathError::new)?;
    let converted = texts_as_strings(&converted)?;
    let converted = roots(&converted);
    Ok(operator_names(&converted))
}

/// Refuses what mitex panics on: it reads the first argument of `\label`, `\includegraphics`,
/// `\caption` and `tabular`, and takes its braces off, without looking whether they are there,
/// and an environment's name the same way. All but `\label` are written as Typst code, which a
/// formula may not hold, so they are refused whatever their arguments.
fn check_arguments(source: &str) -> Result<(), MathError> {
    for node in mitex_parser::parse(source, DEFAULT_SPEC.clone()).descendants() {
        match node.kind() {
            SyntaxKind::ItemCmd => {
                let name = token_text(&node, SyntaxKind::ClauseCommandName).unwrap_or_default();
                match name.as_str() {
                    "\\label" if !first_argument_is_braced(&node) => {
                        return Err(MathError::new("\\label needs a name in braces"));
                    }
                    "\\includegraphics" | "\\caption" => {
                        return Err(MathError::new(format!("{name} is not maths")));
                    }
                    _ => {}
                }
            }
            SyntaxKind::ItemBegin => {
                let name = token_text(&node, SyntaxKind::TokenCommandSym)
                    .ok_or_else(|| MathError::new("\\begin needs an environment's name"))?;
                let name = name.trim();
                if DEFAULT_SPEC.get_env(name).is_some_and(|shape| {
                    matches!(
                        shape.ctx_feature,
                        ContextFeature::IsFigure | ContextFeature::IsTable
                    )
                }) {
                    return Err(MathError::new(format!("{name} is not maths")));
                }
            }
            _ => {}
        }
    }
    Ok(())
}

/// The first token of `kind` directly in `node`: the name of a command, with its backslash, or of
/// the environment a `\begin` starts.
fn token_text(node: &SyntaxNode, kind: SyntaxKind) -> Option<String> {
    node.children_with_tokens()
        .filter_map(|child| child.into_token())
        .find(|token| token.kind() == kind)
        .map(|token| token.text().to_owned())
}

fn first_argument_is_braced(command: &SyntaxNode) -> bool {
    command
        .children()
        .find(|child| child.kind() == SyntaxKind::ClauseArgument)
        .is_some_and(|argument| {
            let text = argument.text().to_string();
            text.len() >= 2 && text.starts_with('{') && text.ends_with('}')
        })
}

/// `#textmath[…];`, mitex's text in maths, as a Typst string: its escapes undone, then the
/// string's own applied.
fn texts_as_strings(converted: &str) -> Result<String, MathError> {
    const START: &str = "#textmath[";
    let mut out = String::with_capacity(converted.len());
    let mut rest = converted;
    while let Some(start) = rest.find(START) {
        out.push_str(&rest[..start]);
        let mut text = String::new();
        let mut characters = rest[start + START.len()..].char_indices();
        let mut end = None;
        while let Some((index, character)) = characters.next() {
            match character {
                '\\' => {
                    if let Some((_, escaped)) = characters.next() {
                        text.push(escaped);
                    }
                }
                ']' => {
                    end = Some(start + START.len() + index + 1);
                    break;
                }
                other => text.push(other),
            }
        }
        let end = end.ok_or_else(|| MathError::new("text in the formula is not closed"))?;
        out.push('"');
        for character in text.chars() {
            if matches!(character, '"' | '\\') {
                out.push('\\');
            }
            out.push(character);
        }
        out.push('"');
        rest = rest[end..].strip_prefix(';').unwrap_or(&rest[end..]);
    }
    out.push_str(rest);
    Ok(out)
}

/// `mitexsqrt(\[n \],x )` as `root(n ,x )`, and `mitexsqrt(x )` as `sqrt(x )`.
fn roots(converted: &str) -> String {
    const CALL: &str = "mitexsqrt(";
    let mut out = String::with_capacity(converted.len());
    let mut rest = converted;
    while let Some(start) = rest.find(CALL) {
        out.push_str(&rest[..start]);
        let after = &rest[start + CALL.len()..];
        match after.strip_prefix("\\[").and_then(|index| {
            index
                .find("\\],")
                .map(|end| (&index[..end], &index[end + "\\],".len()..]))
        }) {
            Some((degree, tail)) => {
                out.push_str("root(");
                out.push_str(degree);
                out.push(',');
                rest = tail;
            }
            None => {
                out.push_str("sqrt(");
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// `operatorname(r a n k )`, a name mitex spells out letter by letter, as `op("rank")`, and
/// `operatornamewithlimits(…)` as `limits(op("…"))`.
fn operator_names(converted: &str) -> String {
    let mut out = String::with_capacity(converted.len());
    let mut rest = converted;
    loop {
        let found = ["operatornamewithlimits(", "operatorname("]
            .iter()
            .filter_map(|call| rest.find(call).map(|at| (at, *call)))
            .min();
        let Some((start, call)) = found else {
            break;
        };
        let after = &rest[start + call.len()..];
        let Some(end) = after.find(')') else {
            break;
        };
        let name: String = after[..end]
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect();
        out.push_str(&rest[..start]);
        let name = format!("op(\"{}\")", name.replace(['"', '\\'], ""));
        if call.starts_with("operatornamewithlimits") {
            out.push_str(&format!("limits({name})"));
        } else {
            out.push_str(&name);
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    out
}
