//! Pure navigation into a supplied PSC snapshot; never resolves filesystem paths.

use folio_hir::Symbol;
use folio_papyrus::{PapyrusDialect, SyntaxKind, SyntaxNode, parse};
use folio_source::{FileId, TextRange};

use crate::IdeSnapshot;

/// Preserve the selected semantic owner when navigating inherited external members.
pub fn referenced_symbol(view: &IdeSnapshot, file: FileId, byte: usize) -> Option<Symbol> {
    super::symbol_at(view, file, byte).map(|item| item.symbol)
}

/// External navigation is limited to script and member identities.
pub fn symbol_script(symbol: &Symbol) -> Option<&str> {
    match symbol {
        Symbol::Script(script)
        | Symbol::ParentReceiver { script }
        | Symbol::Member { script, .. }
        | Symbol::StateMember { script, .. } => Some(script),
        _ => None,
    }
}

/// Identifies declaration names and nominal references in a supplied read-only snapshot.
pub fn external_declaration_symbol(
    text: &str,
    byte: usize,
    dialect: PapyrusDialect,
) -> Option<Symbol> {
    let root = parse(text, dialect).syntax();
    let token = crate::language_help::token_at(&root, byte)?;
    if token.kind() != SyntaxKind::Ident || !dialect.is_identifier(token.text()) {
        return None;
    }
    let range = crate::symbols::token_range(&token);
    let parent = token.parent()?;
    match parent.kind() {
        SyntaxKind::TypeRef | SyntaxKind::ImportDecl => {
            return Some(Symbol::Script(token.text().into()));
        },
        SyntaxKind::ScriptDecl => {
            // Metadata flags can also be legal script names. Only names in
            // ScriptName and Extends positions refer to script definitions.
            let declared = ["scriptname", "extends"].iter().any(|word| {
                name_after(&parent, word).is_some_and(|(_, location)| location == range)
            });
            return declared.then(|| Symbol::Script(token.text().into()));
        },
        _ => {},
    }
    let (name, declaration, state) = exported_member(&parent)?;
    if declaration != range {
        return None;
    }
    let script = root
        .children()
        .find(|node| node.kind() == SyntaxKind::ScriptDecl)?;
    let (owner, _) = name_after(&script, "scriptname")?;
    let symbol = if let Some(state) = state {
        Symbol::StateMember {
            script: owner,
            state,
            name,
        }
    } else {
        Symbol::Member {
            script: owner,
            name,
        }
    };
    (declaration_range(&root, &symbol) == Some(range)).then_some(symbol)
}

/// Find one declaration name in the matching script and state, without checking bodies.
/// Ambiguous declarations produce no navigation.
pub fn external_declaration_range(
    text: &str,
    symbol: &Symbol,
    dialect: PapyrusDialect,
) -> Option<TextRange> {
    declaration_range(&parse(text, dialect).syntax(), symbol)
}

fn declaration_range(root: &SyntaxNode, symbol: &Symbol) -> Option<TextRange> {
    let owner = symbol_script(symbol)?;
    let script = root
        .children()
        .find(|node| node.kind() == SyntaxKind::ScriptDecl)?;
    let (script_name, script_range) = name_after(&script, "scriptname")?;
    if !script_name.eq_ignore_ascii_case(owner) {
        return None;
    }
    let (wanted, wanted_state) = match symbol {
        Symbol::Script(_) => return Some(script_range),
        Symbol::Member { name, .. } => (name.as_str(), None),
        Symbol::StateMember { name, state, .. } => (name.as_str(), Some(state.as_str())),
        _ => return None,
    };
    let mut found = None;
    for node in root.descendants() {
        let Some((name, range, state)) = exported_member(&node) else {
            continue;
        };
        let state_matches = match (wanted_state, state.as_deref()) {
            (None, None) => true,
            (Some(expected), Some(actual)) => expected.eq_ignore_ascii_case(actual),
            _ => false,
        };
        if state_matches && name.eq_ignore_ascii_case(wanted) {
            if found.is_some() {
                return None;
            }
            found = Some(range);
        }
    }
    found
}

/// Accessor functions and locals belong to the enclosing member.
fn exported_member(node: &SyntaxNode) -> Option<(String, TextRange, Option<String>)> {
    let keyword = match node.kind() {
        SyntaxKind::FunctionDecl => "function",
        SyntaxKind::EventDecl => "event",
        SyntaxKind::PropertyDecl => "property",
        SyntaxKind::VariableDecl => "",
        _ => return None,
    };
    let parent = node.parent()?;
    let state = match parent.kind() {
        SyntaxKind::Root => None,
        SyntaxKind::Block => {
            let state = parent
                .parent()
                .filter(|owner| owner.kind() == SyntaxKind::StateDecl)?;
            Some(name_after(&state, "state")?.0)
        },
        _ => return None,
    };
    let (name, range) = name_after(node, keyword)?;
    Some((name, range, state))
}

fn name_after(node: &SyntaxNode, keyword: &str) -> Option<(String, TextRange)> {
    let mut eligible = keyword.is_empty();
    for token in node
        .children_with_tokens()
        .filter_map(folio_papyrus::SyntaxElement::into_token)
    {
        if token.kind() != SyntaxKind::Ident {
            continue;
        }
        if eligible {
            let range = token.text_range();
            return Some((
                token.text().into(),
                TextRange {
                    start: usize::from(range.start()),
                    end: usize::from(range.end()),
                },
            ));
        }
        eligible = token.text().eq_ignore_ascii_case(keyword);
    }
    None
}

#[cfg(test)]
mod tests;
