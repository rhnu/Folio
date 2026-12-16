//! Hover rendering and URI actions at the protocol boundary.
use std::fmt::Write as _;

use folio_hir::Symbol;
use folio_papyrus::PapyrusDialect;
use folio_source::SourceSpan;

use super::{PositionEncoding, ProjectAnalysisView, Value, json, settings};
use crate::protocol::{path_to_uri, percent_decode, range_json};

/// Escape user-authored prose before placing it inside trusted navigation Markdown.
pub(super) fn prose(value: &str) -> String {
    let mut escaped = String::new();
    for ch in value.chars() {
        match ch {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '\\' | '\u{60}' | '*' | '_' | '[' | ']' | '(' | ')' | '#' | '!' | '|' => {
                escaped.push('\\');
                escaped.push(ch);
            },
            _ => escaped.push(ch),
        }
    }
    escaped
}

pub(super) fn encode(value: &str) -> String {
    let mut encoded = String::new();
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            encoded.push(byte as char);
        } else {
            write!(encoded, "%{byte:02X}").expect("formatting into String cannot fail");
        }
    }
    encoded
}

pub(super) fn command_link(title: &str, command: &str, arguments: &Value) -> String {
    format!(
        "[{}](command:{command}?{})",
        prose(title),
        encode(&arguments.to_string())
    )
}

/// A variable-length fence keeps literal defaults inside the highlighted code.
fn code(value: &str, dialect: PapyrusDialect) -> String {
    let value = readable_declaration(value, dialect);
    let longest = value.split(|ch| ch != '~').map(str::len).max().unwrap_or(0);
    let fence = "~".repeat(longest.max(2) + 1);
    format!("{fence}papyrus\n{value}\n{fence}")
}

/// Break long parameter lists at CST-equivalent token boundaries, never inside literals.
fn readable_declaration(value: &str, dialect: PapyrusDialect) -> String {
    let mut lines = Vec::new();
    for line in value.lines() {
        if line.chars().count() <= 88 {
            lines.push(line.to_owned());
            continue;
        }
        let tokens = folio_papyrus::lex(line, dialect);
        let mut depth = 0usize;
        let mut open = None;
        let mut close = None;
        let mut commas = Vec::new();
        for token in tokens {
            match token.kind {
                folio_papyrus::SyntaxKind::LParen => {
                    if depth == 0 {
                        open = Some(token.range.end);
                    }
                    depth += 1;
                },
                folio_papyrus::SyntaxKind::RParen => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        close = Some(token.range.start);
                        break;
                    }
                },
                folio_papyrus::SyntaxKind::Comma if depth == 1 => commas.push(token.range.start),
                _ => {},
            }
        }
        let (Some(open), Some(close)) = (open, close) else {
            lines.push(line.to_owned());
            continue;
        };
        if commas.is_empty() {
            lines.push(line.to_owned());
            continue;
        }
        let mut result = format!("{} \\\n", &line[..open]);
        let mut start = open;
        for end in commas {
            writeln!(result, "    {}, \\", line[start..end].trim())
                .expect("formatting into String cannot fail");
            start = end + 1;
        }
        write!(
            result,
            "    {} \\\n{}",
            line[start..close].trim(),
            &line[close..]
        )
        .expect("formatting into String cannot fail");
        lines.push(result);
    }
    lines.join("\n")
}

pub(super) fn hover_text(
    item: &folio_ide::Hover,
    origin: Option<&str>,
    settings: &settings::EditorSettings,
    markdown: bool,
    links: &[String],
    dialect: PapyrusDialect,
) -> String {
    let mut context = item.owner_script.clone().unwrap_or_else(|| {
        match item.language.as_ref().map(|help| help.dialect) {
            Some(PapyrusDialect::Skyrim) => "Skyrim Papyrus".into(),
            None => "Papyrus".into(),
        }
    });
    if let Some(Symbol::StateMember { state, .. }) = &item.symbol {
        context.push_str(" · ");
        context.push_str(state);
    }
    if settings.hover.details
        && let Some(origin) = origin
    {
        context.push_str(" · ");
        context.push_str(origin);
    }
    let mut header = Vec::new();
    if settings.hover.details {
        header.push(if markdown { prose(&context) } else { context });
    }
    header.push(if markdown {
        code(&item.declaration, dialect)
    } else {
        item.declaration.clone()
    });
    // VS Code's rule has a negative bottom margin; keep it away from the code block.
    let mut sections = vec![header.join("\n\n")];
    if settings.hover.documentation
        && let Some(documentation) = &item.documentation
    {
        let mut text = if markdown {
            documentation
                .lines()
                .map(prose)
                .collect::<Vec<_>>()
                .join("  \n")
        } else {
            documentation.clone()
        };
        if let Some(help) = &item.language {
            if let Some(example) = help.example {
                text.push_str("\n\n");
                text.push_str(&if markdown {
                    code(example, help.dialect)
                } else {
                    example.into()
                });
            }
            text.push_str("\n\n");
            append_reference(&mut text, help.reference_url, markdown);
        }
        sections.push(text);
    }
    if settings.hover.details && !item.details.is_empty() {
        sections.push(
            item.details
                .iter()
                .map(|detail| {
                    if markdown {
                        prose(detail)
                    } else {
                        detail.clone()
                    }
                })
                .collect::<Vec<_>>()
                .join("\n\n"),
        );
    }
    if settings.hover.details && markdown && !links.is_empty() {
        sections.push(links.join(" · "));
    }
    sections.join(if markdown { "\n\n---\n\n" } else { "\n\n" })
}

/// Append a trusted reference using the client's supported prose format.
fn append_reference(text: &mut String, url: &str, markdown: bool) {
    let (prefix, suffix) = if markdown {
        ("[Creation Kit reference (Skyrim)](", ")")
    } else {
        ("Creation Kit reference (Skyrim): ", "")
    };
    write!(text, "{prefix}{url}{suffix}").expect("formatting into String cannot fail");
}

pub(super) fn source_location(
    view: &ProjectAnalysisView,
    span: SourceSpan,
    encoding: PositionEncoding,
) -> Option<Value> {
    let source = view.sources.get(&span.file)?;
    let text = view.analysis.text(span.file)?;
    Some(
        json!({"uri":path_to_uri(&source.canonical_path),"range":range_json(folio_ide::range(text, span.range, encoding)?)}),
    )
}

pub(super) fn virtual_uri(owner: &str) -> String {
    format!("folio-declaration:/{}.psc", encode(owner))
}

/// Virtual names are resolved against the selected API, never as filesystem paths.
pub(super) fn virtual_owner(uri: &str) -> Option<String> {
    let encoded = uri
        .strip_prefix("folio-declaration:/")?
        .strip_suffix(".psc")?;
    let owner = percent_decode(encoded)?;
    (!owner.is_empty() && !owner.contains(['/', '\\', '?', '#'])).then_some(owner)
}

#[cfg(test)]
mod tests;
