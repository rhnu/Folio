//! Semantic occurrences and hierarchy facts for every editor navigation request.
use folio_hir::{ExpressionKind, Symbol, SymbolKey};
use folio_papyrus::SyntaxKind;
use folio_source::{FileId, SourceSpan, TextRange};

use crate::IdeSnapshot;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SymbolOccurrence {
    pub symbol: Symbol,
    pub span: SourceSpan,
    pub definition: Option<SourceSpan>,
}

pub(crate) fn name(symbol: &Symbol) -> &str {
    match symbol {
        Symbol::Script(name)
        | Symbol::ParentReceiver { script: name }
        | Symbol::Intrinsic { name }
        | Symbol::Member { name, .. }
        | Symbol::StateMember { name, .. }
        | Symbol::PropertyAccessor { name, .. }
        | Symbol::Parameter { name, .. }
        | Symbol::Local { name, .. } => name,
    }
}

pub(crate) fn same(left: &Symbol, right: &Symbol) -> bool {
    SymbolKey::new(left) == SymbolKey::new(right)
}

pub(crate) fn collect_occurrences(
    view: &IdeSnapshot,
    file: FileId,
) -> Option<Vec<SymbolOccurrence>> {
    let Some(script) = view.analysis.hir(file) else {
        return Some(Vec::new());
    };
    let mut result = Vec::new();
    if let Some(name) = &script.name {
        result.push(SymbolOccurrence {
            symbol: Symbol::Script(name.text.clone()),
            span: name.span,
            definition: Some(name.span),
        });
    }
    for item in &script.declarations {
        if view.is_cancelled() {
            return None;
        }
        result.push(SymbolOccurrence {
            symbol: item.symbol.clone(),
            span: item.span,
            definition: Some(item.span),
        });
    }
    let mut members = None;
    for (body, fact) in script.expressions() {
        if view.is_cancelled() {
            return None;
        }
        if let Some(binding) = &fact.binding {
            result.push(SymbolOccurrence {
                symbol: binding.symbol.clone(),
                span: binding.name.span,
                definition: binding.definition,
            });
        }
        let ExpressionKind::Call { arguments, .. } = &fact.kind else {
            continue;
        };
        if !arguments.iter().any(|argument| argument.label.is_some()) {
            continue;
        }
        let index = members.get_or_insert_with(|| crate::symbols::MemberIndex::new(&script));
        let Some((member, arguments)) = index.call(body, fact) else {
            continue;
        };
        for argument in arguments {
            let (Some(label), Some(slot)) = (&argument.label, argument.parameter) else {
                continue;
            };
            let Some(parameter) = member.parameters.get(slot) else {
                continue;
            };
            let symbol = Symbol::Parameter {
                owner: Box::new(member.symbol.clone()),
                name: parameter.name.clone(),
            };
            result.push(SymbolOccurrence {
                definition: definition_of(view, &symbol),
                symbol,
                span: label.span,
            });
        }
    }
    if let Some(parse) = view.analysis.parse(file) {
        collect_syntax_occurrences(view, file, &script, &parse, &mut result)?;
    }
    result.sort_by_key(|item| (item.span.range.start, item.span.range.end));
    result.dedup_by(|a, b| a.span == b.span && same(&a.symbol, &b.symbol));
    tracing::debug!(
        ?file,
        occurrences = result.len(),
        "editor file occurrences indexed"
    );
    Some(result)
}

/// Type, parent and import names are declaration syntax outside typed expressions.
fn collect_syntax_occurrences(
    view: &IdeSnapshot,
    file: FileId,
    script: &folio_hir::Script,
    parse: &folio_papyrus::Parse,
    result: &mut Vec<SymbolOccurrence>,
) -> Option<()> {
    for token in parse
        .syntax()
        .descendants_with_tokens()
        .filter_map(folio_papyrus::SyntaxElement::into_token)
        .filter(|token| token.kind() == SyntaxKind::Ident)
    {
        if view.is_cancelled() {
            return None;
        }
        if let Some((name, span)) = super::symbols::script_reference_token(script, file, &token) {
            let definition = view.script_definition(&name);
            let known = definition.is_some() || view.analysis.external_script(&name).is_some();
            if known {
                result.push(SymbolOccurrence {
                    symbol: Symbol::Script(name),
                    span,
                    definition,
                });
            }
        }
    }
    Some(())
}

pub(crate) fn occurrences(view: &IdeSnapshot, file: FileId) -> &[SymbolOccurrence] {
    view.occurrences(file).unwrap_or(&[])
}

pub fn symbol_at(view: &IdeSnapshot, file: FileId, byte: usize) -> Option<SymbolOccurrence> {
    // Occurrences cover identifier tokens, never their enclosing expression.
    // Equal spans keep the declaration-first ordering of collect_occurrences.
    let items = occurrences(view, file);
    let index = items.partition_point(|item| item.span.range.end <= byte);
    let item = items.get(index)?;
    (item.span.range.start <= byte).then(|| item.clone())
}

pub fn references(
    view: &IdeSnapshot,
    file: FileId,
    byte: usize,
    include_declaration: bool,
) -> Vec<SourceSpan> {
    let Some(target) = symbol_at(view, file, byte) else {
        return Vec::new();
    };
    references_to(view, &target, include_declaration)
}

pub fn definition_of(view: &IdeSnapshot, symbol: &Symbol) -> Option<SourceSpan> {
    let definitions = view.definitions(symbol)?;
    (definitions.len() == 1).then(|| definitions[0])
}

pub fn references_of(
    view: &IdeSnapshot,
    symbol: &Symbol,
    include_declaration: bool,
) -> Vec<SourceSpan> {
    let definition = definition_of(view, symbol);
    reference_spans(view, symbol, definition, include_declaration)
}

pub(crate) fn references_to(
    view: &IdeSnapshot,
    target: &SymbolOccurrence,
    include_declaration: bool,
) -> Vec<SourceSpan> {
    reference_spans(view, &target.symbol, target.definition, include_declaration)
}

fn reference_spans(
    view: &IdeSnapshot,
    symbol: &Symbol,
    definition: Option<SourceSpan>,
    include_declaration: bool,
) -> Vec<SourceSpan> {
    let local = matches!(symbol, Symbol::Local { .. } | Symbol::Parameter { .. });
    if local && definition.is_none() {
        return Vec::new();
    }
    let mut result = view
        .references(symbol)
        .unwrap_or(&[])
        .iter()
        .filter(|item| {
            (!local || item.definition == definition)
                && (include_declaration || Some(item.span) != item.definition)
        })
        .map(|item| item.span)
        .collect::<Vec<_>>();
    result.sort_by_key(|span| (span.file, span.range.start, span.range.end));
    result.dedup();
    result
}

pub fn document_highlights(view: &IdeSnapshot, file: FileId, byte: usize) -> Vec<SourceSpan> {
    let Some(target) = symbol_at(view, file, byte) else {
        return Vec::new();
    };
    let local = matches!(
        target.symbol,
        Symbol::Local { .. } | Symbol::Parameter { .. }
    );
    if local && target.definition.is_none() {
        return Vec::new();
    }
    let mut result = occurrences(view, file)
        .iter()
        .filter(|item| {
            same(&item.symbol, &target.symbol) && (!local || item.definition == target.definition)
        })
        .map(|item| item.span)
        .collect::<Vec<_>>();
    result.sort_by_key(|span| (span.range.start, span.range.end));
    result.dedup();
    result
}

pub(crate) fn derives(view: &IdeSnapshot, child: &str, ancestor: &str) -> bool {
    view.hierarchy()
        .is_some_and(|index| index.derives(child, ancestor))
}

/// Derived scripts and callable overrides, including state implementations.
pub fn implementations(view: &IdeSnapshot, file: FileId, byte: usize) -> Vec<SourceSpan> {
    let Some(target) = symbol_at(view, file, byte) else {
        return Vec::new();
    };
    implementations_of(view, &target.symbol)
}

pub fn implementations_of(view: &IdeSnapshot, target: &Symbol) -> Vec<SourceSpan> {
    let mut result = implementation_symbols(view, target)
        .iter()
        .filter_map(|symbol| definition_of(view, symbol))
        .collect::<Vec<_>>();
    result.sort_by_key(|span| (span.file, span.range.start));
    result.dedup();
    result
}

/// Selected source and external descendants share semantic identity; callers choose verified carriers.
pub fn implementation_symbols(view: &IdeSnapshot, target: &Symbol) -> Vec<Symbol> {
    view.hierarchy()
        .and_then(|index| index.implementations(view, target))
        .map_or_else(Vec::new, |symbols| (*symbols).clone())
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WorkspaceSymbol<'a> {
    pub name: &'a str,
    pub kind: u32,
    pub range: TextRange,
    pub container: Option<&'a str>,
}

/// The outline is independent of the current project, provider set and file IDs.
/// Only source names and positions enter the search index, in declaration order.
#[derive(Debug)]
pub struct Outline {
    pub symbols: Vec<crate::DocumentSymbol>,
    names: Vec<OutlineName>,
}

#[derive(Debug)]
struct OutlineName {
    name: String,
    folded: String,
    kind: u32,
    range: TextRange,
    parent: Option<usize>,
}

impl Outline {
    pub fn new(symbols: Vec<crate::DocumentSymbol>) -> Self {
        fn index(
            items: &[crate::DocumentSymbol],
            parent: Option<usize>,
            names: &mut Vec<OutlineName>,
        ) {
            for item in items {
                let id = names.len();
                names.push(OutlineName {
                    name: item.name.clone(),
                    folded: item.name.to_lowercase(),
                    kind: item.kind,
                    range: item.selection_range,
                    parent,
                });
                index(&item.children, Some(id), names);
            }
        }
        let mut names = Vec::new();
        index(&symbols, None, &mut names);
        Self { symbols, names }
    }

    /// Borrow the indexed text so cancelled searches need not clone their matches.
    pub fn search<'a>(
        &'a self,
        lowercase_query: &'a str,
    ) -> impl Iterator<Item = WorkspaceSymbol<'a>> + 'a {
        self.names
            .iter()
            .filter(move |item| item.folded.contains(lowercase_query))
            .map(|item| WorkspaceSymbol {
                name: &item.name,
                kind: item.kind,
                range: item.range,
                container: item.parent.map(|id| self.names[id].name.as_str()),
            })
    }
}

#[cfg(test)]
mod tests;
