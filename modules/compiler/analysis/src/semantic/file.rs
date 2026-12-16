//! Validation and typed body extraction for one source file.
use folio_hir::{BodyNodes, MemberId, MemberKind};

use super::{
    AnalysisCancelled, AnalysisView, BTreeMap, Body, Declaration, FileAnalysis, FileId, Scope,
    SourceSpan, Symbol, SyntaxKind, SyntaxNode, World, diagnostic, key,
};

pub(super) fn analyze_file(
    view: &AnalysisView,
    world: &World,
    file: FileId,
    script_key: &str,
    root: &SyntaxNode,
    result: &mut FileAnalysis,
    cancelled: &dyn Fn() -> bool,
) -> Result<(), AnalysisCancelled> {
    let Some(script) = world.scripts.get(script_key) else {
        return Ok(());
    };
    if let Some(parse) = view.parse(file) {
        for issue in folio_papyrus::validate_declarations(&parse, Some(view.user_flags.as_ref())) {
            result.diagnostics.push(diagnostic(
                issue.code,
                issue.message,
                SourceSpan {
                    file,
                    range: issue.range,
                },
            ));
        }
    }
    let imports = collect_imports(view, world, file, result, cancelled)?;
    // The declaration pass owns the signature and parameter spans, including accessors.
    for (index, member) in result.script.members.iter().enumerate() {
        let MemberKind::Function { global, .. } = member.kind else {
            continue;
        };
        if cancelled() {
            return Err(AnalysisCancelled);
        }
        let Some(node) = root
            .token_at_offset(
                rowan::TextSize::try_from(member.span.range.start)
                    .expect("CST offsets fit TextSize"),
            )
            .right_biased()
            .and_then(|token| {
                token.parent_ancestors().find(|node| {
                    matches!(
                        node.kind(),
                        SyntaxKind::FunctionDecl | SyntaxKind::EventDecl
                    )
                })
            })
        else {
            result.diagnostics.push(diagnostic(
                "semantic.missing-body",
                "callable declaration has no syntax node",
                member.span,
            ));
            continue;
        };
        let mut scope = Scope {
            world,
            file,
            script,
            member,
            global,
            state: match &member.symbol {
                Symbol::StateMember { state, .. } => Some(state.clone()),
                _ => None,
            },
            imports: &imports,
            locals: BTreeMap::new(),
            declared: Vec::new(),
            nodes: BodyNodes::default(),
            declarations: &mut result.script.declarations,
            diagnostics: &mut result.diagnostics,
            fill_missing_arguments: view.fill_missing_arguments,
            cancelled,
            interrupted: false,
        };
        scope.collect_parameters();
        let statements = node
            .children()
            .find(|child| child.kind() == SyntaxKind::Block)
            .map_or_default(|block| scope.block(&block));
        if scope.interrupted || cancelled() {
            return Err(AnalysisCancelled);
        }
        result.script.bodies.push(Body {
            member: MemberId(index),
            nodes: scope.nodes,
            entry: statements,
        });
    }
    Ok(())
}

/// Validate imports while retaining every known import in declaration order.
fn collect_imports(
    view: &AnalysisView,
    world: &World,
    file: FileId,
    result: &mut FileAnalysis,
    cancelled: &dyn Fn() -> bool,
) -> Result<Vec<String>, AnalysisCancelled> {
    let mut imports = Vec::new();
    if let Some(declarations) = view.located_declarations(file) {
        for item in declarations.iter() {
            if cancelled() {
                return Err(AnalysisCancelled);
            }
            if let Declaration::Import { name } = &item.declaration {
                if world.scripts.contains_key(&key(name)) {
                    imports.push(name.clone());
                } else {
                    result.diagnostics.push(diagnostic(
                        "semantic.unknown-import",
                        format!("unknown import {name}"),
                        SourceSpan {
                            file,
                            range: item.range,
                        },
                    ));
                }
            }
        }
    }
    Ok(imports)
}

pub(super) fn callable_name(node: &SyntaxNode) -> Option<String> {
    let keyword = if node.kind() == SyntaxKind::EventDecl {
        "event"
    } else {
        "function"
    };
    let mut saw_keyword = false;
    for token in node
        .children_with_tokens()
        .take_while(|item| item.kind() != SyntaxKind::ParameterList)
        .filter_map(rowan::NodeOrToken::into_token)
    {
        if token.kind() != SyntaxKind::Ident {
            continue;
        }
        if saw_keyword {
            return Some(token.text().to_string());
        }
        saw_keyword = token.text().eq_ignore_ascii_case(keyword);
    }
    None
}
