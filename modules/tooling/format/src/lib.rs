//! Conservative, lossless Papyrus source formatting over the parsed CST.

use folio_papyrus::{PapyrusDialect, SyntaxError, SyntaxKind, SyntaxToken, parse};

const INDENT: &str = "    ";

/// A source file that cannot be formatted without guessing its structure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FormatError {
    Syntax(Vec<SyntaxError>),
    ChangedTokens,
}

/// Formats supported Papyrus syntax while retaining every nontrivia token.
///
/// # Errors
/// Returns an error for invalid source syntax or a candidate that changes its tokens.
#[tracing::instrument(skip(source), fields(bytes = source.len()))]
pub fn format_source(source: &str, dialect: PapyrusDialect) -> Result<String, FormatError> {
    let parsed = parse(source, dialect);
    if !parsed.errors.is_empty() {
        tracing::debug!(
            errors = parsed.errors.len(),
            "formatting rejected invalid syntax"
        );
        return Err(FormatError::Syntax(parsed.errors));
    }
    let tokens = parsed
        .syntax()
        .descendants_with_tokens()
        .filter_map(folio_papyrus::SyntaxElement::into_token)
        .collect::<Vec<_>>();
    let mut formatted = String::with_capacity(source.len());
    let mut offset = 0;
    let mut first = 0;
    while offset < source.len() {
        let (content_end, line_end) = line_end(source, offset);
        // Tokens are ordered and disjoint. A multiline token remains current
        // until the next physical line begins beyond its end.
        while tokens
            .get(first)
            .is_some_and(|token| usize::from(token.text_range().end()) <= offset)
        {
            first += 1;
        }
        let mut after = first;
        while tokens
            .get(after)
            .is_some_and(|token| usize::from(token.text_range().start()) < content_end)
        {
            after += 1;
        }
        let line = &tokens[first..after];
        let continued = first > 0
            && tokens[first - 1].kind() == SyntaxKind::Continuation
            && usize::from(tokens[first - 1].text_range().end()) == offset;
        let protected = continued
            || line
                .first()
                .is_some_and(|token| usize::from(token.text_range().start()) < offset)
            || line
                .last()
                .is_some_and(|token| usize::from(token.text_range().end()) > content_end);
        if protected {
            formatted.push_str(&source[offset..content_end]);
        } else {
            render_line(&mut formatted, line, dialect);
        }
        formatted.push_str(&source[content_end..line_end]);
        offset = line_end;
    }
    if !formatted.is_empty() && !formatted.ends_with(['\r', '\n']) {
        formatted.push_str(preferred_newline(source));
    }
    let check = parse(&formatted, dialect);
    if !check.errors.is_empty()
        || !significant(&tokens).eq(significant(
            &check
                .syntax()
                .descendants_with_tokens()
                .filter_map(folio_papyrus::SyntaxElement::into_token)
                .collect::<Vec<_>>(),
        ))
    {
        tracing::warn!("formatted candidate changed syntax tokens");
        return Err(FormatError::ChangedTokens);
    }
    tracing::debug!(changed = formatted != source, "source formatted");
    Ok(formatted)
}

fn line_end(source: &str, start: usize) -> (usize, usize) {
    let bytes = source.as_bytes();
    let mut end = start;
    while end < bytes.len() && bytes[end] != b'\n' && bytes[end] != b'\r' {
        end += 1;
    }
    let after = if bytes.get(end) == Some(&b'\r') && bytes.get(end + 1) == Some(&b'\n') {
        end + 2
    } else if end < bytes.len() {
        end + 1
    } else {
        end
    };
    (end, after)
}

fn preferred_newline(source: &str) -> &'static str {
    if source.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    }
}

fn significant(tokens: &[SyntaxToken]) -> impl Iterator<Item = (SyntaxKind, &str)> {
    tokens
        .iter()
        .filter(|token| !matches!(token.kind(), SyntaxKind::Whitespace | SyntaxKind::Newline))
        .map(|token| (token.kind(), token.text()))
}

fn render_line(output: &mut String, tokens: &[SyntaxToken], dialect: PapyrusDialect) {
    let mut meaningful = tokens
        .iter()
        .filter(|token| !matches!(token.kind(), SyntaxKind::Whitespace | SyntaxKind::Newline))
        .peekable();
    let Some(first) = meaningful.peek() else {
        return;
    };
    let mut depth = first
        .parent()
        .into_iter()
        .flat_map(|parent| parent.ancestors())
        .filter(|node| node.kind() == SyntaxKind::Block)
        .count();
    if first.kind() == SyntaxKind::Ident
        && first
            .parent()
            .is_some_and(|parent| parent.kind() == SyntaxKind::Block)
        && dialect.is_keyword(first.text())
    {
        depth = depth.saturating_sub(1);
    }
    for _ in 0..depth {
        output.push_str(INDENT);
    }
    let mut previous: Option<&SyntaxToken> = None;
    for token in meaningful {
        if let Some(before) = previous
            && needs_space(before, token, dialect)
        {
            output.push(' ');
        }
        output.push_str(token.text());
        previous = Some(token);
    }
}

fn needs_space(previous: &SyntaxToken, current: &SyntaxToken, dialect: PapyrusDialect) -> bool {
    let left = previous.kind();
    let right = current.kind();
    if matches!(
        right,
        SyntaxKind::Comma | SyntaxKind::RParen | SyntaxKind::RBracket | SyntaxKind::Dot
    ) {
        return false;
    }
    if matches!(
        left,
        SyntaxKind::LParen | SyntaxKind::LBracket | SyntaxKind::Dot | SyntaxKind::Bang
    ) {
        return false;
    }
    if matches!(right, SyntaxKind::LParen | SyntaxKind::LBracket) {
        return right == SyntaxKind::LParen
            && left == SyntaxKind::Ident
            && previous.parent().is_some_and(|parent| {
                matches!(
                    parent.kind(),
                    SyntaxKind::IfStmt
                        | SyntaxKind::ElseIfClause
                        | SyntaxKind::WhileStmt
                        | SyntaxKind::ReturnStmt
                )
            })
            && dialect.is_keyword(previous.text());
    }
    if matches!(left, SyntaxKind::Plus | SyntaxKind::Minus)
        && previous
            .parent()
            .is_some_and(|node| node.kind() == SyntaxKind::UnaryExpr)
    {
        return false;
    }
    true
}

#[cfg(test)]
mod tests;
