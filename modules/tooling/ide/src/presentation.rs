//! Source and portable declarations share one presentation and virtual source format.
use std::{collections::HashMap, fmt::Write, sync::Arc};

use folio_format_declarations::{Member, MemberData, PropertyAccess};
use folio_hir::{Symbol, SymbolKey};
use folio_papyrus::SyntaxKind;
use folio_source::{LineIndex, TextRange};

use crate::{Hover, IdeSnapshot, navigation::same, symbols};

pub fn hover_symbol(view: &IdeSnapshot, symbol: &Symbol) -> Option<Hover> {
    if let Symbol::Intrinsic { name } = symbol {
        return intrinsic_hover(name, None);
    }
    hover_at_definition(view, symbol, None)
}

pub(crate) fn intrinsic_hover(name: &str, receiver: Option<&folio_hir::Type>) -> Option<Hover> {
    let signature = folio_analysis::intrinsic_signature(name, receiver)?;
    let parameters = signature
        .parameters
        .iter()
        .map(|(name, ty, default)| {
            format!(
                "{} {}{}",
                crate::display_type(ty),
                name,
                default
                    .as_ref()
                    .map_or(String::new(), |value| format!(" = {value}"))
            )
        })
        .collect::<Vec<_>>()
        .join(", ");
    let declaration = if signature.callable {
        format!(
            "{}Function {}({parameters})",
            if signature.result == folio_hir::Type::Void {
                String::new()
            } else {
                format!("{} ", crate::display_type(&signature.result))
            },
            signature.name
        )
    } else {
        format!(
            "{} Property {}",
            crate::display_type(&signature.result),
            signature.name
        )
    };
    Some(Hover {
        content: declaration.clone(),
        declaration,
        documentation: None,
        language: None,
        details: vec![if signature.callable {
            "Compiler intrinsic".into()
        } else {
            "Read-only array length".into()
        }],
        symbol: Some(Symbol::Intrinsic {
            name: signature.name,
        }),
        span: None,
        owner_script: None,
    })
}

pub(crate) fn intrinsic_call_member(
    callee: &folio_hir::ExpressionFact,
    receiver: Option<&folio_hir::Type>,
) -> Option<folio_hir::MemberFact> {
    let Symbol::Intrinsic { name } = &callee.binding.as_ref()?.symbol else {
        return None;
    };
    let signature = folio_analysis::intrinsic_signature(name, receiver)?;
    let span = callee.span;
    Some(folio_hir::MemberFact {
        symbol: Symbol::Intrinsic {
            name: signature.name,
        },
        kind: folio_hir::MemberKind::Function {
            event: false,
            global: false,
            native: false,
        },
        ty: signature.result,
        parameters: signature
            .parameters
            .into_iter()
            .map(|(name, ty, default)| folio_hir::ParameterFact {
                name,
                ty,
                default: default.map_or(
                    folio_hir::ParameterDefault::Required,
                    folio_hir::ParameterDefault::Literal,
                ),
                span,
            })
            .collect(),
        flags: Vec::new(),
        initial_literal: None,
        span,
    })
}

pub(crate) fn hover_at_definition(
    view: &IdeSnapshot,
    symbol: &Symbol,
    definition: Option<folio_source::SourceSpan>,
) -> Option<Hover> {
    if let Symbol::Intrinsic { name } = symbol {
        return intrinsic_hover(name, None);
    }
    let owner = symbols::owner_script(symbol);
    let at = definition.or_else(|| view.definitions(symbol)?.first().copied());
    if let Some(at) = at {
        return source_hover(view, symbol, at, owner);
    }
    let mut details = Vec::new();
    let (declaration, documentation) = if let Symbol::Script(name) = symbol {
        let external = view.analysis.external_script(name)?;
        (script_header(external), external.documentation.clone())
    } else {
        let member = external_member(view, symbol)?;
        if matches!(member.data, MemberData::UnknownCallable { .. }) {
            details.push("Callable kind was not recoverable from PEX".into());
        }
        let unknown = member
            .parameters()
            .iter()
            .filter(|parameter| {
                matches!(
                    parameter.default,
                    folio_format_declarations::ParameterDefault::Unknown
                )
            })
            .map(|parameter| parameter.name.as_str())
            .collect::<Vec<_>>();
        if !unknown.is_empty() {
            details.push(format!(
                "Defaults not recoverable from PEX: {}",
                unknown.join(", ")
            ));
        }
        (member_declaration(member), member.documentation.clone())
    };
    Some(Hover {
        content: declaration.clone(),
        symbol: Some(symbol.clone()),
        declaration,
        documentation,
        language: None,
        details,
        span: None,
        owner_script: owner,
    })
}

/// Present a source declaration using its precise bound definition.
fn source_hover(
    view: &IdeSnapshot,
    symbol: &Symbol,
    at: folio_source::SourceSpan,
    owner: Option<String>,
) -> Option<Hover> {
    if view.is_cancelled() {
        return None;
    }
    let file = at.file;
    let script = view.analysis.hir(file)?;
    let found = script
        .declarations
        .iter()
        .find(|item| at == item.span && same(&item.symbol, symbol));
    let parse = view.analysis.parse(file)?;
    let token = crate::language_help::token_at(&parse.syntax(), at.range.start)?;
    let node = token
        .parent()?
        .ancestors()
        .filter(|node| {
            matches!(
                node.kind(),
                SyntaxKind::ScriptDecl
                    | SyntaxKind::FunctionDecl
                    | SyntaxKind::EventDecl
                    | SyntaxKind::PropertyDecl
                    | SyntaxKind::VariableDecl
                    | SyntaxKind::Parameter
            )
        })
        .find(|node| at.range.end <= usize::from(node.text_range().end()))?;
    let declaration = folio_papyrus::declaration_header(&node);
    let documentation = folio_papyrus::declaration_documentation(&node);
    let details = match symbol {
        Symbol::Local { .. } => vec!["Local variable".into()],
        Symbol::Parameter { .. } => vec!["Parameter".into()],
        _ => Vec::new(),
    };
    let content = if let Some(item) = found {
        symbols::describe_symbol(&script, symbol, &item.ty)
    } else {
        declaration.clone()
    };
    Some(Hover {
        content,
        symbol: Some(symbol.clone()),
        declaration,
        documentation,
        language: None,
        details,
        span: Some(at),
        owner_script: owner,
    })
}

pub(crate) fn external_member<'a>(view: &'a IdeSnapshot, symbol: &Symbol) -> Option<&'a Member> {
    let owner = symbols::owner_script(symbol)?;
    let script = view.analysis.external_script(&owner)?;
    let (members, namespace, name) = match symbol {
        Symbol::Member {
            namespace, name, ..
        } => (&script.members, *namespace, name),
        Symbol::StateMember { state, name, .. } => {
            let state = state.to_lowercase();
            let selected = script
                .states
                .iter()
                .find(|item| item.name.to_lowercase() == state)?;
            (
                &selected.members,
                folio_hir::MemberNamespace::Callable,
                name,
            )
        },
        _ => return None,
    };
    let key = name.to_lowercase();
    members
        .iter()
        .find(|member| member.kind().namespace() == namespace && member.name.to_lowercase() == key)
}

/// Formatting into a String is infallible; keep that invariant at one boundary.
fn append_format(text: &mut String, args: std::fmt::Arguments<'_>) {
    text.write_fmt(args).expect("writing to String cannot fail");
}

fn script_header(script: &folio_format_declarations::Script) -> String {
    let mut header = format!("Scriptname {}", script.name);
    if let Some(parent) = &script.parent {
        append_format(&mut header, format_args!(" Extends {parent}"));
    }
    if script.is_native {
        header.push_str(" Native");
    }
    for flag in &script.flags {
        if flag.eq_ignore_ascii_case("native") {
            continue;
        }
        header.push(' ');
        header.push_str(flag);
    }
    header
}

fn member_header(member: &Member) -> String {
    let parameters = member
        .parameters()
        .iter()
        .map(|parameter| {
            let default = parameter
                .default
                .literal()
                .map_or(String::new(), |value| format!(" = {value}"));
            format!("{} {}{default}", parameter.ty, parameter.name)
        })
        .collect::<Vec<_>>()
        .join(", ");
    let mut header = match &member.data {
        MemberData::Function { return_type, .. } => format!(
            "{}Function {}({parameters})",
            return_type
                .as_ref()
                .map_or(String::new(), |ty| format!("{ty} ")),
            member.name
        ),
        MemberData::UnknownCallable { return_type, .. } => format!(
            "{}Callable {}({parameters})",
            return_type
                .as_ref()
                .map_or(String::new(), |ty| format!("{ty} ")),
            member.name
        ),
        MemberData::Event { .. } => format!("Event {}({parameters})", member.name),
        MemberData::Variable {
            ty,
            initial_literal,
        } => format!(
            "{ty} {}{}",
            member.name,
            initial_literal
                .as_ref()
                .map_or(String::new(), |value| format!(" = {value}"))
        ),
        MemberData::Property {
            ty,
            access,
            initial_literal,
        } => {
            let auto = match access {
                PropertyAccess::Auto => " Auto",
                PropertyAccess::AutoReadOnly => " AutoReadOnly",
                PropertyAccess::Manual { .. } => "",
            };
            format!(
                "{ty} Property {}{}{auto}",
                member.name,
                initial_literal
                    .as_ref()
                    .map_or(String::new(), |value| format!(" = {value}"))
            )
        },
    };
    if member.is_global() {
        header.push_str(" Global");
    }
    if member.is_native() {
        header.push_str(" Native");
    }
    for flag in &member.flags {
        if ["global", "native", "auto", "autoreadonly"]
            .iter()
            .any(|word| flag.eq_ignore_ascii_case(word))
        {
            continue;
        }
        header.push(' ');
        header.push_str(flag);
    }
    header
}

fn member_declaration(member: &Member) -> String {
    let mut declaration = member_header(member);
    if let MemberData::Property {
        ty,
        access: PropertyAccess::Manual { readable, writable },
        ..
    } = &member.data
    {
        if *readable {
            append_format(
                &mut declaration,
                format_args!("\n    {ty} Function Get()\n    EndFunction"),
            );
        }
        if *writable {
            append_format(
                &mut declaration,
                format_args!("\n    Function Set({ty} value)\n    EndFunction"),
            );
        }
        declaration.push_str("\nEndProperty");
    }
    declaration
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DeclarationDocument {
    pub text: Arc<str>,
    pub declarations: Vec<(Symbol, TextRange)>,
    ranges: HashMap<SymbolKey, Option<TextRange>>,
    lines: Arc<LineIndex>,
}

impl DeclarationDocument {
    pub(crate) fn new(text: Arc<str>, declarations: Vec<(Symbol, TextRange)>) -> Self {
        let mut ranges = HashMap::with_capacity(declarations.len());
        for (symbol, range) in &declarations {
            // A duplicated declaration in an edited dependency has no unique target.
            ranges
                .entry(SymbolKey::new(symbol))
                .and_modify(|value| *value = None)
                .or_insert(Some(*range));
        }
        let lines = Arc::new(LineIndex::from_arc(Arc::clone(&text)));
        Self {
            text,
            declarations,
            ranges,
            lines,
        }
    }

    pub(crate) fn span(&self, symbol: &Symbol) -> Option<TextRange> {
        self.ranges.get(&SymbolKey::new(symbol)).copied().flatten()
    }

    pub fn declaration_range(
        &self,
        symbol: &Symbol,
        encoding: crate::PositionEncoding,
    ) -> Option<crate::Range> {
        let range = self.span(symbol)?;
        crate::PositionIndex {
            text: &self.text,
            lines: Arc::clone(&self.lines),
        }
        .range(range, encoding)
    }
}

/// Virtual documents are shared by requests against the same selected declarations.
pub fn declaration_document(
    view: &IdeSnapshot,
    script_name: &str,
) -> Option<Arc<DeclarationDocument>> {
    view.api_document(script_name)
}

/// Render only recovered API facts; the virtual document contains no invented bodies.
pub(crate) fn render_document(script: &folio_format_declarations::Script) -> DeclarationDocument {
    let mut declarations = vec![(
        Symbol::Script(script.name.clone()),
        TextRange {
            start: 11,
            end: 11 + script.name.len(),
        },
    )];
    let mut text = script_header(script);
    text.push('\n');
    append_documentation(&mut text, script.documentation.as_deref());
    text.push('\n');
    for import in &script.imports {
        append_format(&mut text, format_args!("Import {import}\n"));
    }
    for item in &script.members {
        append_member(
            &mut text,
            item,
            Symbol::Member {
                namespace: item.kind().namespace(),
                script: script.name.clone(),
                name: item.name.clone(),
            },
            &mut declarations,
        );
    }
    for state in &script.states {
        append_format(
            &mut text,
            format_args!(
                "{}State {}\n",
                if state.auto { "Auto " } else { "" },
                state.name
            ),
        );
        append_documentation(&mut text, state.documentation.as_deref());
        for item in &state.members {
            append_member(
                &mut text,
                item,
                Symbol::StateMember {
                    script: script.name.clone(),
                    state: state.name.clone(),
                    name: item.name.clone(),
                },
                &mut declarations,
            );
        }
        text.push_str("EndState\n\n");
    }
    DeclarationDocument::new(text.into(), declarations)
}

fn append_documentation(text: &mut String, documentation: Option<&str>) {
    if let Some(doc) = documentation {
        text.push_str("{\n");
        text.push_str(doc);
        text.push_str("\n}\n");
    }
}

fn append_member(
    text: &mut String,
    item: &Member,
    symbol: Symbol,
    declarations: &mut Vec<(Symbol, TextRange)>,
) {
    let header = member_header(item);
    let prefix = match &item.data {
        MemberData::Variable { ty, .. } => ty.len() + 1,
        MemberData::Property { ty, .. } => ty.len() + 10,
        _ => {
            header
                .find(&format!(" {}(", item.name))
                .expect("callable header contains its name")
                + 1
        },
    };
    if matches!(item.data, MemberData::UnknownCallable { .. }) {
        text.push_str("; ");
    }
    let start = text.len() + prefix;
    declarations.push((
        symbol,
        TextRange {
            start,
            end: start + item.name.len(),
        },
    ));
    text.push_str(&header);
    text.push('\n');
    if matches!(item.data, MemberData::UnknownCallable { .. }) {
        text.push_str("; Callable kind is unknown in this PEX API.\n");
    }
    for parameter in item.parameters().iter().filter(|parameter| {
        matches!(
            parameter.default,
            folio_format_declarations::ParameterDefault::Unknown
        )
    }) {
        append_format(
            text,
            format_args!(
                "; Default for {} is unknown in this PEX API.\n",
                parameter.name
            ),
        );
    }
    append_documentation(text, item.documentation.as_deref());
    match &item.data {
        MemberData::Function { native: false, .. } => text.push_str("EndFunction\n"),
        MemberData::Event { native: false, .. } => text.push_str("EndEvent\n"),
        MemberData::Property {
            ty,
            access: PropertyAccess::Manual { readable, writable },
            ..
        } => {
            if *readable {
                append_format(
                    text,
                    format_args!("    {ty} Function Get()\n    EndFunction\n"),
                );
            }
            if *writable {
                append_format(
                    text,
                    format_args!("    Function Set({ty} value)\n    EndFunction\n"),
                );
            }
            text.push_str("EndProperty\n");
        },
        _ => {},
    }
    text.push('\n');
}

#[cfg(test)]
mod tests;
