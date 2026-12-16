//! Literal decoding shared by lowering and editor value previews.

use crate::{PapyrusDialect, SyntaxKind, SyntaxNode, lexer::literal_tokens};

/// Extract a declaration literal while preserving spaces inside string tokens.
/// Trivia between a numeric minus and its value is not part of the stored value.
pub fn constant_literal_text(node: &SyntaxNode) -> Option<String> {
    crate::is_constant_literal(node)
        .then(|| normalize_constant_literal_text(&node.text().to_string()))
        .flatten()
}

/// Normalize literal syntax from either source or an external declaration carrier.
/// This validates shape only: type/range/escape validation belongs to the decoders.
/// An interior physical newline needs a backslash to continue the expression.
pub fn normalize_constant_literal_text(text: &str) -> Option<String> {
    normalized_literal(text).map(|(_, spelling)| spelling)
}

fn normalized_literal(text: &str) -> Option<(SyntaxKind, String)> {
    let text = text.trim_matches([' ', '\t', '\r', '\n']);
    let mut tokens = literal_tokens(text);
    tokens.retain(|token| !token.kind.is_trivia() || token.ends_line(text));
    match tokens.as_slice() {
        [token]
            if matches!(token.kind, SyntaxKind::Number | SyntaxKind::String)
                || (token.kind == SyntaxKind::Ident
                    && ["true", "false", "none"]
                        .iter()
                        .any(|word| token.text(text).eq_ignore_ascii_case(word))) =>
        {
            Some((token.kind, token.text(text).to_owned()))
        },
        [minus, value] if minus.kind == SyntaxKind::Minus && value.kind == SyntaxKind::Number => {
            Some((SyntaxKind::Number, format!("-{}", value.text(text))))
        },
        _ => None,
    }
}

/// Declaration constants require their declared type, with Int-to-Float widening
/// and None reference initialization. Runtime expression conversions are separate.
pub fn constant_literal_matches_type(text: &str, ty: &str, dialect: PapyrusDialect) -> bool {
    let Some((kind, spelling)) = normalized_literal(text) else {
        return false;
    };
    let ty = ty.trim();
    match kind {
        SyntaxKind::Number if spelling.contains('.') => {
            ty.eq_ignore_ascii_case("float") && spelling.parse::<f32>().is_ok_and(f32::is_finite)
        },
        SyntaxKind::Number => {
            (ty.eq_ignore_ascii_case("int") || ty.eq_ignore_ascii_case("float"))
                && integer_value(&spelling).is_some()
        },
        SyntaxKind::String => {
            ty.eq_ignore_ascii_case("string") && string_value(&spelling).is_some()
        },
        SyntaxKind::Ident
            if spelling.eq_ignore_ascii_case("true") || spelling.eq_ignore_ascii_case("false") =>
        {
            ty.eq_ignore_ascii_case("bool")
        },
        SyntaxKind::Ident if spelling.eq_ignore_ascii_case("none") => dialect
            .type_shape(ty)
            .is_some_and(|(element, array)| array || !dialect.is_primitive(element)),
        _ => false,
    }
}

/// Decode decimal signed values and unsigned 32-bit hexadecimal bit patterns.
/// Explicit minus retains signed-magnitude limits pending compiler evidence.
pub fn decode_integer_literal(text: &str) -> Option<i32> {
    // Unary plus remains a Folio expression extension, while declaration
    // constant syntax is restricted to an optional numeric minus.
    let normalized = if let Some(positive) = text.trim().strip_prefix('+') {
        let value = normalize_constant_literal_text(positive)?;
        if value.starts_with('-') {
            return None;
        }
        value
    } else {
        normalize_constant_literal_text(text)?
    };
    integer_value(&normalized)
}

fn integer_value(normalized: &str) -> Option<i32> {
    let (negative, digits) = if let Some(digits) = normalized.strip_prefix('-') {
        (true, digits)
    } else {
        (false, normalized)
    };
    let (radix, digits) = match digits
        .strip_prefix("0x")
        .or_else(|| digits.strip_prefix("0X"))
    {
        Some(hex) => (16, hex),
        None => (10, digits),
    };
    if digits.is_empty()
        || !digits.bytes().all(|byte| match radix {
            16 => byte.is_ascii_hexdigit(),
            _ => byte.is_ascii_digit(),
        })
    {
        return None;
    }
    let magnitude = i64::from_str_radix(digits, radix).ok()?;
    if radix == 16 && !negative {
        // SDK masks use the high bit: 0x80000000 is MIN, 0xFFFFFFFF is -1.
        let bits = u32::try_from(magnitude).ok()?;
        return Some(i32::from_ne_bytes(bits.to_ne_bytes()));
    }
    let value = if negative { -magnitude } else { magnitude };
    i32::try_from(value).ok()
}

/// Decode a quoted string once, so an escaped backslash never starts another escape.
pub fn decode_string_literal(text: &str) -> Option<String> {
    string_value(&normalize_constant_literal_text(text)?)
}

fn string_value(normalized: &str) -> Option<String> {
    let body = normalized.strip_prefix('"')?.strip_suffix('"')?;
    let mut out = String::with_capacity(body.len());
    let mut chars = body.chars();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            if matches!(ch, '"' | '\n' | '\r') {
                return None;
            }
            out.push(ch);
            continue;
        }
        out.push(match chars.next()? {
            'n' => '\n',
            'r' => '\r',
            't' => '\t',
            '\\' => '\\',
            '"' => '"',
            _ => return None,
        });
    }
    Some(out)
}

#[cfg(test)]
mod tests;
