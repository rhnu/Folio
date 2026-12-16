//! Pure navigation into a supplied PSC snapshot; never resolves filesystem paths.

use std::sync::Arc;

use folio_hir::{MemberNamespace, Symbol, SymbolKey};
use folio_papyrus::{PapyrusDialect, SyntaxKind, SyntaxNode, parse};
use folio_source::{FileId, TextRange};

use crate::{DeclarationDocument, IdeSnapshot, symbols::declaration_name};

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
                declaration_name(&parent, word).is_some_and(|(_, location)| location == range)
            });
            return declared.then(|| Symbol::Script(token.text().into()));
        },
        _ => {},
    }
    let script = root
        .children()
        .find(|node| node.kind() == SyntaxKind::ScriptDecl)?;
    let (owner, _) = declaration_name(&script, "scriptname")?;
    let (symbol, declaration) = exported_member(&parent, &owner)?;
    if declaration != range {
        return None;
    }
    let key = SymbolKey::new(&symbol);
    let mut matches = declarations(&root, &owner).filter(|(item, _)| SymbolKey::new(item) == key);
    (matches.next()?.1 == range && matches.next().is_none()).then_some(symbol)
}

pub(crate) fn psc_document(text: Arc<str>, dialect: PapyrusDialect) -> DeclarationDocument {
    let root = parse(&text, dialect).syntax();
    let mut names = Vec::new();
    if let Some(script) = root
        .children()
        .find(|node| node.kind() == SyntaxKind::ScriptDecl)
        && let Some((owner, range)) = declaration_name(&script, "scriptname")
    {
        names.push((Symbol::Script(owner.clone()), range));
        names.extend(declarations(&root, &owner));
    }
    DeclarationDocument::new(text, names)
}

/// Only the root and state blocks export members. Avoid scanning statement bodies.
fn declarations<'a>(
    root: &'a SyntaxNode,
    owner: &'a str,
) -> impl Iterator<Item = (Symbol, TextRange)> + 'a {
    let state_members = root
        .children()
        .filter(|node| node.kind() == SyntaxKind::StateDecl)
        .flat_map(|state| state.children())
        .filter(|block| block.kind() == SyntaxKind::Block)
        .flat_map(|block| block.children());
    root.children()
        .chain(state_members)
        .filter_map(|node| exported_member(&node, owner))
}

/// Accessor functions and locals belong to the enclosing member.
fn exported_member(node: &SyntaxNode, owner: &str) -> Option<(Symbol, TextRange)> {
    let (keyword, namespace) = match node.kind() {
        SyntaxKind::FunctionDecl => ("function", MemberNamespace::Callable),
        SyntaxKind::EventDecl => ("event", MemberNamespace::Callable),
        SyntaxKind::PropertyDecl => ("property", MemberNamespace::Property),
        SyntaxKind::VariableDecl => ("", MemberNamespace::Variable),
        _ => return None,
    };
    let parent = node.parent()?;
    let (name, range) = declaration_name(node, keyword)?;
    let symbol = match parent.kind() {
        SyntaxKind::Root => Symbol::Member {
            namespace,
            script: owner.into(),
            name,
        },
        SyntaxKind::Block if namespace == MemberNamespace::Callable => {
            let state = parent
                .parent()
                .filter(|owner| owner.kind() == SyntaxKind::StateDecl)?;
            Symbol::StateMember {
                script: owner.into(),
                state: declaration_name(&state, "state")?.0,
                name,
            }
        },
        _ => return None,
    };
    Some((symbol, range))
}

#[cfg(test)]
mod tests;
