//! Editor symbol views derived from the parser and the shared typed HIR.

use std::{borrow::Cow, collections::HashMap};

use folio_hir::{
    Argument, Body, Dispatch, ExpressionFact, ExpressionKind, MemberFact, MemberKind,
    ParameterDefault, ParameterFact, Script, Symbol, SymbolKey, Type,
};
use folio_papyrus::{FunctionAst, PapyrusDialect, SyntaxKind, SyntaxNode, declaration_header};
use folio_source::{FileId, SourceSpan, TextRange};

use crate::{IdeSnapshot, display_type, navigation::name as symbol_name};

fn contains(span: SourceSpan, byte: usize) -> bool {
    span.range.start <= byte && byte < span.range.end
}

fn node_range(node: &SyntaxNode) -> TextRange {
    let range = node.text_range();
    TextRange {
        start: usize::from(range.start()),
        end: usize::from(range.end()),
    }
}

pub(crate) fn token_range(token: &folio_papyrus::SyntaxToken) -> TextRange {
    let range = token.text_range();
    TextRange {
        start: usize::from(range.start()),
        end: usize::from(range.end()),
    }
}

/// Returns the script that owns a bound symbol, including locals and parameters.
pub(crate) fn owner_script(symbol: &Symbol) -> Option<String> {
    match symbol {
        Symbol::Script(name) | Symbol::ParentReceiver { script: name } => Some(name.clone()),
        Symbol::Member { script, .. }
        | Symbol::StateMember { script, .. }
        | Symbol::PropertyAccessor { script, .. } => Some(script.clone()),
        Symbol::Parameter { owner, .. } | Symbol::Local { owner, .. } => owner_script(owner),
        Symbol::Intrinsic { .. } => None,
    }
}

fn members(script: &Script) -> impl Iterator<Item = &MemberFact> {
    script
        .members
        .iter()
        .chain(&script.external_members)
        .chain(&script.referenced_members)
}

pub(crate) fn find_member<'a>(script: &'a Script, symbol: &Symbol) -> Option<&'a MemberFact> {
    let key = SymbolKey::new(symbol);
    members(script).find(|member| SymbolKey::new(&member.symbol) == key)
}

/// Batch queries reuse member identities without walking all SDK members per expression.
pub(crate) struct MemberIndex<'a>(HashMap<SymbolKey, &'a MemberFact>);

impl<'a> MemberIndex<'a> {
    pub(crate) fn new(script: &'a Script) -> Self {
        let mut index = HashMap::new();
        for member in members(script) {
            index
                .entry(SymbolKey::new(&member.symbol))
                .or_insert(member);
        }
        Self(index)
    }

    fn get(&self, symbol: &Symbol) -> Option<&'a MemberFact> {
        self.0.get(&SymbolKey::new(symbol)).copied()
    }

    /// Only checked calls have a target and a usable parameter map.
    pub(crate) fn call<'b>(
        &self,
        body: &Body,
        expression: &'b ExpressionFact,
    ) -> Option<(Cow<'a, MemberFact>, &'b [Argument])> {
        let ExpressionKind::Call {
            callee,
            target: Some(target),
            arguments,
            ..
        } = &expression.kind
        else {
            return None;
        };
        let callee = &body[*callee];
        let binding = callee.binding.as_ref()?;
        let member = if matches!(binding.symbol, Symbol::Intrinsic { .. }) {
            let receiver = match target.dispatch {
                Dispatch::ArrayFind { array, .. } => Some(&body[array].ty),
                Dispatch::Method {
                    receiver: Some(owner),
                } => Some(&body[owner].ty),
                _ => None,
            };
            Cow::Owned(crate::presentation::intrinsic_call_member(
                callee, receiver,
            )?)
        } else {
            Cow::Borrowed(self.get(&binding.symbol)?)
        };
        Some((member, arguments))
    }
}

fn parameter_label(parameter: &ParameterFact) -> String {
    let default = match &parameter.default {
        ParameterDefault::Literal(value) => format!(" = {value}"),
        ParameterDefault::Required => String::new(),
        ParameterDefault::Unknown => " = ?".into(),
    };
    format!(
        "{} {}{default}",
        display_type(&parameter.ty),
        parameter.name
    )
}

pub(crate) fn signature(member: &MemberFact) -> String {
    let name = symbol_name(&member.symbol);
    let args = member
        .parameters
        .iter()
        .map(parameter_label)
        .collect::<Vec<_>>()
        .join(", ");
    let base = match member.kind {
        MemberKind::Function { event: true, .. } => format!("Event {name}({args})"),
        MemberKind::UnknownCallable { .. } if member.ty == Type::Void => {
            format!("Callable {name}({args})")
        },
        MemberKind::UnknownCallable { .. } => {
            format!("{} Callable {name}({args})", display_type(&member.ty))
        },
        MemberKind::Function { .. } if member.ty == Type::Void => {
            format!("Function {name}({args})")
        },
        MemberKind::Function { .. } => {
            format!("{} Function {name}({args})", display_type(&member.ty))
        },
        MemberKind::Property { .. } => format!("{} Property {name}", display_type(&member.ty)),
        MemberKind::Variable => format!("{} {name}", display_type(&member.ty)),
    };
    let global = matches!(
        member.kind,
        MemberKind::Function { global: true, .. } | MemberKind::UnknownCallable { global: true }
    );
    if member.flags.is_empty() && global {
        format!("{base} Global")
    } else if member.flags.is_empty() {
        base
    } else {
        format!("{base} {}", member.flags.join(" "))
    }
}

/// Formats a resolved symbol with its name and callable shape where available.
pub(crate) fn describe_symbol(script: &Script, symbol: &Symbol, ty: &Type) -> String {
    let owner = owner_script(symbol);
    let header = if let Some(member) = find_member(script, symbol) {
        signature(member)
    } else {
        match symbol {
            Symbol::Script(name) => format!("script {name}"),
            Symbol::Intrinsic { name } => crate::presentation::intrinsic_hover(name, None)
                .map_or_else(
                    || format!("{name}: {}", display_type(ty)),
                    |hover| hover.declaration,
                ),
            _ => format!("{}: {}", symbol_name(symbol), display_type(ty)),
        }
    };
    match symbol {
        Symbol::Member { .. } | Symbol::StateMember { .. } | Symbol::PropertyAccessor { .. } => {
            format!("{}\nDeclared in {}", header, owner.unwrap_or_default())
        },
        Symbol::Parameter { .. } => format!("parameter {header}"),
        Symbol::Local { .. } => format!("local {header}"),
        _ => header,
    }
}

/// Finds a script name written as a type, import, or parent without inventing a binding.
pub(crate) fn script_reference(
    view: &IdeSnapshot,
    file: FileId,
    byte: usize,
) -> Option<(String, SourceSpan)> {
    let parse = view.analysis.parse(file)?;
    let token = parse
        .syntax()
        .token_at_offset(byte.try_into().ok()?)
        .right_biased()?;
    if !contains(
        SourceSpan {
            file,
            range: token_range(&token),
        },
        byte,
    ) {
        return None;
    }
    let script = view.analysis.hir(file)?;
    script_reference_token(&script, file, &token)
}

/// Classifies an already visited token, keeping occurrence enumeration to one syntax walk.
pub(crate) fn script_reference_token(
    script: &Script,
    file: FileId,
    token: &folio_papyrus::SyntaxToken,
) -> Option<(String, SourceSpan)> {
    if token.kind() != SyntaxKind::Ident {
        return None;
    }
    let parent = token.parent()?;
    let name = token.text();
    let eligible = parent.kind() == SyntaxKind::TypeRef
        || (parent.kind() == SyntaxKind::ImportDecl && !name.eq_ignore_ascii_case("import"))
        || (parent.kind() == SyntaxKind::ScriptDecl
            && script
                .parent
                .as_ref()
                .is_some_and(|item| contains(item.span, token_range(token).start)));
    if !eligible
        || ["int", "float", "bool", "string", "none"]
            .iter()
            .any(|item| name.eq_ignore_ascii_case(item))
    {
        return None;
    }
    Some((
        name.to_string(),
        SourceSpan {
            file,
            range: token_range(token),
        },
    ))
}

/// Navigates only to selected PSC source spans; external declaration carriers have no `FileId`.
pub fn source_declaration(view: &IdeSnapshot, file: FileId, byte: usize) -> Option<SourceSpan> {
    crate::symbol_at(view, file, byte)?.definition
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SemanticTokenKind {
    Class,
    Type,
    Namespace,
    Function,
    Method,
    Event,
    Property,
    Variable,
    Parameter,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SemanticToken {
    pub range: TextRange,
    pub kind: SemanticTokenKind,
    pub declaration: bool,
    pub readonly: bool,
}

fn classify(index: &MemberIndex<'_>, symbol: &Symbol) -> (SemanticTokenKind, bool) {
    let kind = match symbol {
        Symbol::Script(_) | Symbol::ParentReceiver { .. } => SemanticTokenKind::Class,
        Symbol::Intrinsic { .. } => SemanticTokenKind::Method,
        Symbol::Member { .. } | Symbol::StateMember { .. } | Symbol::PropertyAccessor { .. } => {
            match index.get(symbol).map(|item| &item.kind) {
                Some(MemberKind::Function { event: true, .. }) => SemanticTokenKind::Event,
                Some(
                    MemberKind::Function { global: true, .. }
                    | MemberKind::UnknownCallable { global: true },
                ) => SemanticTokenKind::Function,
                Some(MemberKind::Function { .. } | MemberKind::UnknownCallable { .. }) => {
                    SemanticTokenKind::Method
                },
                Some(MemberKind::Property { read_only, .. }) => {
                    return (SemanticTokenKind::Property, *read_only);
                },
                Some(MemberKind::Variable) | None => SemanticTokenKind::Variable,
            }
        },
        Symbol::Parameter { .. } => SemanticTokenKind::Parameter,
        Symbol::Local { .. } => SemanticTokenKind::Variable,
    };
    (kind, false)
}

/// Classifies identifiers using typed bindings, plus parser roles for type names.
pub fn semantic_tokens(view: &IdeSnapshot, file: FileId) -> Vec<SemanticToken> {
    let Some(script) = view.analysis.hir(file) else {
        return Vec::new();
    };
    let mut tokens = std::collections::BTreeMap::<(usize, usize), SemanticToken>::new();
    let mut add = |range: TextRange, kind, declaration, readonly| {
        if range.start < range.end {
            tokens.insert(
                (range.start, range.end),
                SemanticToken {
                    range,
                    kind,
                    declaration,
                    readonly,
                },
            );
        }
    };
    if let Some(parse) = view.analysis.parse(file) {
        for node in parse.syntax().descendants() {
            if node.kind() == SyntaxKind::TypeRef || node.kind() == SyntaxKind::ImportDecl {
                for token in node
                    .children_with_tokens()
                    .filter_map(folio_papyrus::SyntaxElement::into_token)
                {
                    if token.kind() != SyntaxKind::Ident
                        || token.text().eq_ignore_ascii_case("import")
                    {
                        continue;
                    }
                    let kind = if ["int", "float", "bool", "string"]
                        .iter()
                        .any(|name| token.text().eq_ignore_ascii_case(name))
                    {
                        SemanticTokenKind::Type
                    } else {
                        SemanticTokenKind::Class
                    };
                    add(token_range(&token), kind, false, false);
                }
            } else if node.kind() == SyntaxKind::StateDecl
                && let Some((_, range)) = declaration_name(&node, "state")
            {
                add(range, SemanticTokenKind::Namespace, true, false);
            }
        }
    }
    if let Some(parent) = &script.parent {
        add(parent.span.range, SemanticTokenKind::Class, false, false);
    }
    let index = MemberIndex::new(&script);
    for occurrence in crate::navigation::occurrences(view, file) {
        let (kind, readonly) = classify(&index, &occurrence.symbol);
        add(
            occurrence.span.range,
            kind,
            occurrence.definition == Some(occurrence.span),
            readonly,
        );
    }
    for (_, expression) in script.expressions() {
        if let ExpressionKind::ArrayLength { name, .. } = &expression.kind {
            add(name.span.range, SemanticTokenKind::Property, false, true);
        }
    }
    tokens.into_values().collect()
}

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(remote = "TextRange")]
struct OutlineRange {
    start: usize,
    end: usize,
}

#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct DocumentSymbol {
    pub name: String,
    pub detail: String,
    pub kind: u32,
    #[serde(with = "OutlineRange")]
    pub range: TextRange,
    #[serde(with = "OutlineRange")]
    pub selection_range: TextRange,
    pub children: Vec<Self>,
}

pub(crate) fn declaration_name(node: &SyntaxNode, keyword: &str) -> Option<(String, TextRange)> {
    let mut after = keyword.is_empty();
    for token in node
        .children_with_tokens()
        .filter_map(folio_papyrus::SyntaxElement::into_token)
    {
        if token.kind() != SyntaxKind::Ident {
            continue;
        }
        if after {
            return Some((token.text().into(), token_range(&token)));
        }
        after = token.text().eq_ignore_ascii_case(keyword);
    }
    None
}

fn node_symbol(node: &SyntaxNode) -> Option<DocumentSymbol> {
    let (mut kind, keyword) = match node.kind() {
        SyntaxKind::ScriptDecl => (5, "scriptname"),
        SyntaxKind::StateDecl => (3, "state"),
        SyntaxKind::FunctionDecl => (6, "function"),
        SyntaxKind::EventDecl => (24, "event"),
        SyntaxKind::PropertyDecl => (7, "property"),
        SyntaxKind::VariableDecl => (13, ""),
        _ => return None,
    };
    let (name, selection_range) = declaration_name(node, keyword)?;
    if let Some(function) = FunctionAst::cast(node.clone())
        && function.modifiers().iter().any(|flag| flag == "global")
    {
        kind = 12;
    }
    let detail = match node.kind() {
        SyntaxKind::StateDecl | SyntaxKind::ScriptDecl => String::new(),
        _ => declaration_header(node),
    };
    // Only direct block children are declarations. Traversing descendant blocks
    // would also add local variables from methods and accessors to the outline.
    let children =
        if node.kind() == SyntaxKind::StateDecl || node.kind() == SyntaxKind::PropertyDecl {
            node.children()
                .filter(|child| child.kind() == SyntaxKind::Block)
                .flat_map(|block| block.children())
                .filter_map(|child| node_symbol(&child))
                .collect()
        } else {
            Vec::new()
        };
    Some(DocumentSymbol {
        name,
        detail,
        kind,
        range: node_range(node),
        selection_range,
        children,
    })
}

/// Returns an outline for an open buffer while the project is still loading.
pub fn syntax_outline(text: &str, dialect: PapyrusDialect) -> Vec<DocumentSymbol> {
    outline(&folio_papyrus::parse(text, dialect).syntax())
}

/// A ready project uses the same syntax-only outline, backed by its existing parse.
pub fn document_symbols(view: &IdeSnapshot, file: FileId) -> &[DocumentSymbol] {
    view.outline_ref(file)
        .map_or(&[], |outline| outline.symbols.as_slice())
}

pub(crate) fn outline(syntax: &SyntaxNode) -> Vec<DocumentSymbol> {
    let mut symbols = syntax
        .children()
        .filter_map(|node| node_symbol(&node))
        .collect::<Vec<_>>();
    if let Some(index) = symbols.iter().position(|item| item.kind == 5) {
        let mut root = symbols.remove(index);
        root.range = node_range(syntax);
        root.children = symbols;
        vec![root]
    } else {
        symbols
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SignatureInfo {
    pub label: String,
    pub parameters: Vec<String>,
    pub active_parameter: usize,
    pub documentation: Option<String>,
    pub symbol: Option<Symbol>,
}

/// Uses the innermost typed call and its declaration-order argument map.
pub fn signature_help(view: &IdeSnapshot, file: FileId, byte: usize) -> Option<SignatureInfo> {
    let script = view.analysis.hir(file)?;
    let (body, call) = script
        .expressions()
        .filter(|(_, fact)| {
            fact.span.range.start <= byte
                && byte <= fact.span.range.end
                && matches!(fact.kind, ExpressionKind::Call { .. })
        })
        .min_by_key(|(_, fact)| fact.span.range.end - fact.span.range.start)?;
    let (member, arguments) = MemberIndex::new(&script).call(body, call)?;
    let active_parameter = if let Some(current) = arguments
        .iter()
        .find(|arg| body[arg.value].span.range.end >= byte)
    {
        current.parameter?
    } else {
        // An incomplete trailing comma has no argument node yet.
        (0..member.parameters.len())
            .find(|slot| !arguments.iter().any(|arg| arg.parameter == Some(*slot)))
            .unwrap_or_else(|| member.parameters.len().saturating_sub(1))
    };
    let presentation = crate::hover_symbol(view, &member.symbol);
    let unknown_default = member
        .parameters
        .iter()
        .any(|parameter| parameter.default == ParameterDefault::Unknown);
    let documentation = presentation.as_ref().and_then(|hover| {
        let mut parts = hover.documentation.iter().cloned().collect::<Vec<_>>();
        if unknown_default || matches!(member.kind, MemberKind::UnknownCallable { .. }) {
            parts.extend(hover.details.iter().cloned());
        }
        (!parts.is_empty()).then(|| parts.join("\n\n"))
    });
    // Keep parameter labels literal substrings of the displayed signature.
    // Unknown defaults remain visible even with documentation disabled.
    let label = presentation
        .filter(|_| !unknown_default)
        .map_or_else(|| signature(&member), |hover| hover.declaration);
    Some(SignatureInfo {
        documentation,
        symbol: Some(member.symbol.clone()),
        label,
        parameters: member.parameters.iter().map(parameter_label).collect(),
        active_parameter,
    })
}
