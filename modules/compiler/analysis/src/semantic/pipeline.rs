//! Ordered declaration collection and export phases for coherent semantic views.
use super::{
    AnalysisCancelled, AnalysisView, Arc, BTreeMap, Declaration, DeclarationFact, Diagnostic,
    FileAnalysis, FileId, HashSet, HirMemberKind, MemberFact, MemberInfo, MemberKind, NameRef,
    ParameterFact, RelatedLocation, Script, ScriptInfo, Severity, SourceSpan, StateFact, Symbol,
    SyntaxKind, SyntaxNode, TextRange, WorkingAnalysis, World, diagnostic, enclosing_name, key,
    member_from_source, name_token, source_declaration_node, token_span,
};

/// Collect source scripts before the next analysis phase.
pub(super) fn collect_source_scripts(
    view: &AnalysisView,
    cancelled: &dyn Fn() -> bool,
    analysis: &mut WorkingAnalysis,
    world: &mut World,
    file_scripts: &mut BTreeMap<FileId, String>,
) -> Result<(), AnalysisCancelled> {
    for file in view.file_ids() {
        if cancelled() {
            return Err(AnalysisCancelled);
        }
        let mut file_analysis = FileAnalysis {
            script: Script {
                dialect: view.dialect(file).expect("source file has a dialect"),
                ..Script::default()
            },
            diagnostics: Vec::new(),
        };
        if let Some(parse) = view.parse(file) {
            for error in &parse.errors {
                file_analysis.diagnostics.push(diagnostic(
                    "papyrus.syntax",
                    error.message.clone(),
                    SourceSpan {
                        file,
                        range: error.range,
                    },
                ));
            }
        }
        if let Some(located) = view.located_declarations(file) {
            for item in located.iter() {
                if let Declaration::Script {
                    name,
                    parent,
                    flags,
                } = &item.declaration
                {
                    file_analysis.script.flags.clone_from(flags);
                    let node = source_declaration_node(view, file, item.range);
                    let name_span = node
                        .as_ref()
                        .and_then(|node| name_token(node, &["scriptname"]))
                        .map_or(
                            SourceSpan {
                                file,
                                range: item.range,
                            },
                            |token| token_span(file, &token),
                        );
                    let name_ref = NameRef {
                        text: name.clone(),
                        span: name_span,
                    };
                    if let Some(parent) = parent {
                        let parent_span = node
                            .as_ref()
                            .and_then(|node| {
                                node.children_with_tokens()
                                    .filter_map(rowan::NodeOrToken::into_token)
                                    .filter(|token| token.kind() == SyntaxKind::Ident)
                                    .find(|token| token.text().eq_ignore_ascii_case(parent))
                            })
                            .map_or(name_span, |token| token_span(file, &token));
                        file_analysis.script.parent = Some(NameRef {
                            text: parent.clone(),
                            span: parent_span,
                        });
                    }
                    file_analysis.script.name = Some(name_ref);
                    if let Some(previous) = world.scripts.get(&key(name)) {
                        let mut error = diagnostic(
                            "semantic.duplicate-script",
                            format!("duplicate script {name}"),
                            name_span,
                        );
                        if let Some(location) = previous.definition {
                            error.related.push(RelatedLocation {
                                span: location,
                                message: "previous script".into(),
                            });
                        }
                        file_analysis.diagnostics.push(error);
                    } else {
                        file_scripts.insert(file, key(name));
                        world.scripts.insert(
                            key(name),
                            Arc::new(ScriptInfo {
                                dialect: file_analysis.script.dialect,
                                name: name.clone(),
                                parent: parent.clone(),
                                definition: Some(name_span),
                                members: super::MemberTable::default(),
                                states: BTreeMap::new(),
                            }),
                        );
                    }
                    break;
                }
            }
        }
        analysis.files.insert(file, file_analysis);
    }
    Ok(())
}

/// Collect external scripts before the next analysis phase.
pub(super) fn collect_external_scripts(
    view: &AnalysisView,
    cancelled: &dyn Fn() -> bool,
    analysis: &mut WorkingAnalysis,
    world: &mut World,
) -> Result<(), AnalysisCancelled> {
    analysis
        .project_diagnostics
        .extend(view.external_declarations.diagnostics.iter().cloned());
    for external in &view.external_declarations.entries {
        if cancelled() {
            return Err(AnalysisCancelled);
        }
        let k = key(&external.info.name);
        if world.scripts.contains_key(&k) {
            analysis.project_diagnostics.push(Diagnostic::new(
                "semantic.duplicate-script",
                Severity::Error,
                format!(
                    "external script {} conflicts with selected source",
                    external.info.name
                ),
            ));
            continue;
        }
        analysis
            .project_diagnostics
            .extend(external.diagnostics.iter().cloned());
        world.scripts.insert(k, Arc::clone(&external.info));
    }
    Ok(())
}

/// Reopened blocks contribute to one runtime state, keeping its first source location.
fn collect_state(states: &mut Vec<StateFact>, name: &str, flags: &[String], span: SourceSpan) {
    let auto = flags.iter().any(|flag| flag.eq_ignore_ascii_case("auto"));
    if let Some(state) = states
        .iter_mut()
        .find(|state| state.name.eq_ignore_ascii_case(name))
    {
        state.auto |= auto;
    } else {
        states.push(StateFact {
            name: name.to_owned(),
            auto,
            span,
        });
    }
}

/// Collect source members before the next analysis phase.
pub(super) fn collect_source_members(
    view: &AnalysisView,
    cancelled: &dyn Fn() -> bool,
    analysis: &mut WorkingAnalysis,
    world: &mut World,
    file_scripts: &BTreeMap<FileId, String>,
) -> Result<(), AnalysisCancelled> {
    // Source member signatures are collected before bodies to support mutual calls.
    for (&file, script_key) in file_scripts {
        if cancelled() {
            return Err(AnalysisCancelled);
        }
        let Some(located) = view.located_declarations(file) else {
            continue;
        };
        let file_analysis = analysis
            .files
            .get_mut(&file)
            .expect("file_scripts only contains initialized source files");
        let info = world
            .scripts
            .get_mut(script_key)
            .expect("selected source has a signature");
        if super::reuse::reuse_declarations(view, file, script_key, file_analysis, info) {
            continue;
        }
        let script = Arc::make_mut(info);
        for item in located.iter() {
            if cancelled() {
                return Err(AnalysisCancelled);
            }
            match &item.declaration {
                Declaration::State { name, flags } => {
                    collect_state(
                        &mut file_analysis.script.states,
                        name,
                        flags,
                        SourceSpan {
                            file,
                            range: item.range,
                        },
                    );
                    continue;
                },
                Declaration::Script { .. } | Declaration::Import { .. } => continue,
                _ => {},
            }
            let Some(node) = source_declaration_node(view, file, item.range) else {
                continue;
            };
            if let Some(member) = member_from_source(file, &node, &item.declaration, script.dialect)
            {
                if let Some(property) = enclosing_name(&node, SyntaxKind::PropertyDecl, "property")
                {
                    let mut accessor =
                        source_member_fact(&node, &item.declaration, &script.name, &member);
                    accessor.symbol = Symbol::PropertyAccessor {
                        script: script.name.clone(),
                        property,
                        name: member.name,
                    };
                    file_analysis.script.members.push(accessor);
                    continue;
                }
                register_source_member(script, file_analysis, &node, &item.declaration, member);
            }
        }
    }
    Ok(())
}

fn register_source_member(
    script: &mut ScriptInfo,
    file_analysis: &mut FileAnalysis,
    node: &SyntaxNode,
    declaration: &Declaration,
    member: MemberInfo,
) {
    let member_key = key(&member.name);
    let state = enclosing_name(node, SyntaxKind::StateDecl, "state");
    let previous = match &state {
        Some(state) => script
            .states
            .get(&key(state))
            .and_then(|members| members.get(&member_key)),
        None => script.members.get(&member_key),
    };
    if let Some(previous) = previous {
        let mut error = diagnostic(
            "semantic.duplicate-member",
            format!("duplicate member {}", member.name),
            member
                .definition
                .expect("source members retain declaration spans"),
        );
        if let Some(location) = previous.definition {
            error.related.push(RelatedLocation {
                span: location,
                message: "previous member".into(),
            });
        }
        file_analysis.diagnostics.push(error);
        return;
    }
    file_analysis.script.declarations.push(DeclarationFact {
        symbol: if let Some(state) = &state {
            Symbol::StateMember {
                script: script.name.clone(),
                state: state.clone(),
                name: member.name.clone(),
            }
        } else {
            Symbol::Member {
                namespace: member.kind.namespace(),
                script: script.name.clone(),
                name: member.name.clone(),
            }
        },
        ty: member.ty.clone(),
        span: member
            .definition
            .expect("source members retain declaration spans"),
    });
    file_analysis
        .script
        .members
        .push(source_member_fact(node, declaration, &script.name, &member));
    if let Some(state) = state {
        script
            .states
            .entry(key(&state))
            .or_default()
            .insert(member_key, member);
    } else {
        script.members.insert(member_key, member);
    }
}

/// Preserve the source member shape and origin independently of signature indexing.
fn source_member_fact(
    node: &SyntaxNode,
    declaration: &Declaration,
    script_name: &str,
    member: &MemberInfo,
) -> MemberFact {
    let source_symbol = if let Some(state) = enclosing_name(node, SyntaxKind::StateDecl, "state") {
        Symbol::StateMember {
            script: script_name.to_owned(),
            state,
            name: member.name.clone(),
        }
    } else {
        Symbol::Member {
            namespace: member.kind.namespace(),
            script: script_name.to_owned(),
            name: member.name.clone(),
        }
    };
    let (kind, flags) = source_member_shape(declaration);
    let mut parameters = parameter_facts(
        member,
        member
            .definition
            .expect("source members retain declaration spans"),
    );
    if let Some(list) = node
        .children()
        .find(|child| child.kind() == SyntaxKind::ParameterList)
    {
        for (param, node) in parameters.iter_mut().zip(
            list.children()
                .filter(|node| node.kind() == SyntaxKind::Parameter),
        ) {
            if let Some(token) = node
                .children_with_tokens()
                .filter_map(rowan::NodeOrToken::into_token)
                .find(|t| t.kind() == SyntaxKind::Ident)
            {
                param.span = token_span(param.span.file, &token);
            }
        }
    }
    let initial_literal = folio_papyrus::declaration_initializer(node)
        .and_then(|expr| folio_papyrus::constant_literal_text(&expr));
    MemberFact {
        symbol: source_symbol,
        kind,
        ty: member.ty.clone(),
        parameters,
        flags,
        initial_literal,
        span: member
            .definition
            .expect("source members retain declaration spans"),
    }
}

/// Export inherited members before the next analysis phase.
pub(super) fn export_inherited_members(
    analysis: &mut WorkingAnalysis,
    world: &World,
    file_scripts: &BTreeMap<FileId, String>,
) {
    let by_script = file_scripts
        .iter()
        .map(|(&file, name)| (name, file))
        .collect::<BTreeMap<_, _>>();
    // Export the resolved ancestor layout once, so lowering never reopens source or external declarations.
    for (&file, script_key) in file_scripts {
        let mut inherited = Vec::new();
        let mut seen = HashSet::new();
        let mut uncertain_overrides = HashSet::new();
        let mut override_diagnostics = Vec::new();
        let mut current = world
            .scripts
            .get(script_key)
            .and_then(|script| script.parent.clone());
        while let Some(parent_name) = current.as_ref() {
            let parent_key = key(parent_name);
            if !seen.insert(parent_key.clone()) {
                break;
            }
            let Some(parent) = world.scripts.get(&parent_key) else {
                break;
            };
            for member in &analysis.files[&file].script.members {
                if !matches!(member.kind, HirMemberKind::Function { .. }) {
                    continue;
                }
                let (identity, inherited_member) = match &member.symbol {
                    Symbol::Member { name, .. } => {
                        (key(name), parent.members.callables.get(&key(name)))
                    },
                    Symbol::StateMember { state, name, .. } => (
                        format!("{}:{}", key(state), key(name)),
                        parent
                            .states
                            .get(&key(state))
                            .and_then(|members| members.get(&key(name))),
                    ),
                    _ => continue,
                };
                if inherited_member.is_some_and(|item| item.kind == MemberKind::UnknownCallable)
                    && uncertain_overrides.insert(identity)
                {
                    override_diagnostics.push(
                        Diagnostic::new(
                            "semantic.override-ambiguous",
                            Severity::Error,
                            "cannot override a declaration whose event/function kind is unknown",
                        )
                        .at(member.span),
                    );
                }
            }
            if let Some(&parent_file) = by_script.get(&parent_key) {
                inherited.extend(analysis.files[&parent_file].script.members.iter().cloned());
            } else {
                let at = analysis.files[&file].script.parent.as_ref().map_or(
                    SourceSpan {
                        file,
                        range: TextRange { start: 0, end: 0 },
                    },
                    |name| name.span,
                );
                inherited.extend(parent.members.values().map(|member| {
                    external_member_fact(
                        member,
                        Symbol::Member {
                            namespace: member.kind.namespace(),
                            script: parent.name.clone(),
                            name: member.name.clone(),
                        },
                        at,
                    )
                }));
            }
            current.clone_from(&parent.parent);
        }
        analysis
            .files
            .get_mut(&file)
            .expect("file_scripts only contains initialized source files")
            .script
            .external_members = inherited;
        analysis
            .files
            .get_mut(&file)
            .expect("file_scripts only contains initialized source files")
            .diagnostics
            .extend(override_diagnostics);
    }
}

/// Export referenced members before the next analysis phase.
pub(super) fn export_referenced_members(
    analysis: &mut WorkingAnalysis,
    world: &World,
    file_scripts: &BTreeMap<FileId, String>,
) {
    use folio_hir::{MemberNamespace, SymbolKey};
    let source_members = analysis
        .files
        .values()
        .flat_map(|file| file.script.members.iter())
        .map(|member| (SymbolKey::new(&member.symbol), member))
        .collect::<std::collections::HashMap<_, _>>();
    let mut exports = Vec::new();
    for &file in file_scripts.keys() {
        let script = &analysis.files[&file].script;
        let mut seen = script
            .members
            .iter()
            .chain(&script.external_members)
            .map(|member| SymbolKey::new(&member.symbol))
            .collect::<HashSet<_>>();
        let mut referenced = Vec::new();
        for (_, fact) in script.expressions() {
            let Some(binding) = &fact.binding else {
                continue;
            };
            let symbol = &binding.symbol;
            let (Symbol::Member {
                script: owner,
                name,
                ..
            }
            | Symbol::StateMember {
                script: owner,
                name,
                ..
            }) = symbol
            else {
                continue;
            };
            let identity = SymbolKey::new(symbol);
            if !seen.insert(identity.clone()) {
                continue;
            }
            if let Some(source) = source_members.get(&identity) {
                referenced.push((*source).clone());
                continue;
            }
            let Some(owner) = world.scripts.get(&key(owner)) else {
                continue;
            };
            let members = match symbol {
                Symbol::Member {
                    namespace: MemberNamespace::Property,
                    ..
                } => &owner.members.properties,
                Symbol::Member {
                    namespace: MemberNamespace::Variable,
                    ..
                } => &owner.members.fields,
                Symbol::Member {
                    namespace: MemberNamespace::Callable,
                    ..
                } => &owner.members.callables,
                Symbol::StateMember { state, .. } => {
                    let Some(members) = owner.states.get(&key(state)) else {
                        continue;
                    };
                    members
                },
                _ => continue,
            };
            if let Some(member) = members.get(&key(name)) {
                referenced.push(external_member_fact(
                    member,
                    symbol.clone(),
                    binding.name.span,
                ));
            }
        }
        exports.push((file, referenced));
    }
    for (file, referenced) in exports {
        analysis
            .files
            .get_mut(&file)
            .expect("initialized script")
            .script
            .referenced_members = referenced;
    }
}

/// Convert source declaration metadata into the shared HIR member shape.
fn source_member_shape(declaration: &Declaration) -> (HirMemberKind, Vec<String>) {
    match declaration {
        Declaration::Variable { flags, .. } => (HirMemberKind::Variable, flags.clone()),
        Declaration::Property { flags, .. } => {
            let read_only = flags
                .iter()
                .any(|flag| flag.eq_ignore_ascii_case("autoreadonly"));
            (
                HirMemberKind::Property {
                    auto: read_only || flags.iter().any(|flag| flag.eq_ignore_ascii_case("auto")),
                    read_only,
                },
                flags.clone(),
            )
        },
        Declaration::Function { modifiers, .. } | Declaration::Event { modifiers, .. } => (
            HirMemberKind::Function {
                event: matches!(declaration, Declaration::Event { .. }),
                global: modifiers
                    .iter()
                    .any(|flag| flag.eq_ignore_ascii_case("global")),
                native: modifiers
                    .iter()
                    .any(|flag| flag.eq_ignore_ascii_case("native")),
            },
            modifiers.clone(),
        ),
        _ => unreachable!(),
    }
}

fn parameter_facts(member: &MemberInfo, at: SourceSpan) -> Vec<ParameterFact> {
    member
        .parameters
        .iter()
        .map(|(name, ty, default)| ParameterFact {
            name: name.clone(),
            ty: ty.clone(),
            default: match default {
                folio_format_declarations::ParameterDefault::Required => {
                    folio_hir::ParameterDefault::Required
                },
                folio_format_declarations::ParameterDefault::Unknown => {
                    folio_hir::ParameterDefault::Unknown
                },
                folio_format_declarations::ParameterDefault::Literal(value) => {
                    folio_hir::ParameterDefault::Literal(value.clone())
                },
            },
            span: at,
        })
        .collect()
}

/// Project external declaration facts without reopening API source data.
fn external_member_fact(member: &super::MemberInfo, symbol: Symbol, at: SourceSpan) -> MemberFact {
    MemberFact {
        symbol,
        kind: match member.kind {
            MemberKind::Variable => HirMemberKind::Variable,
            MemberKind::Property => HirMemberKind::Property {
                auto: member.property.auto(),
                read_only: member.property.read_only(),
            },
            MemberKind::UnknownCallable => HirMemberKind::UnknownCallable {
                global: member.global,
            },
            MemberKind::Function | MemberKind::Event => HirMemberKind::Function {
                event: member.kind == MemberKind::Event,
                global: member.global,
                native: member.native,
            },
        },
        ty: member.ty.clone(),
        parameters: parameter_facts(member, at),
        flags: Vec::new(),
        initial_literal: None,
        span: at,
    }
}
