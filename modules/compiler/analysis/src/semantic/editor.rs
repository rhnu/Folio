//! Prefix selection uses indexed checker names before candidate materialization.
use folio_hir::{ExpressionFact, ReceiverKind};

use super::{
    AnalysisCancelled, AnalysisView, AnalyzedFile, BTreeMap, BTreeSet, Declaration, FileId,
    HirMemberKind, MemberFact, MemberInfo, ScriptInfo, Symbol, SyntaxKind, SyntaxNode, Type, World,
    enclosing_name, key, lookup_callable_member, lookup_member, lookup_state_member, span,
};

pub(crate) fn completion_candidates(
    view: &AnalysisView,
    file: FileId,
    byte: usize,
    receiver: Option<&ExpressionFact>,
    prefix: &str,
    cancelled: &dyn Fn() -> bool,
) -> Result<Vec<crate::CompletionCandidate>, AnalysisCancelled> {
    view.try_warm_semantics(cancelled)?;
    checkpoint(cancelled)?;
    let analysis = view.semantic();
    let Some(facts) = analysis.file(file) else {
        return Ok(Vec::new());
    };
    let Some(name) = &facts.script.name else {
        return Ok(Vec::new());
    };
    let world = &analysis.world;
    let Some(current) = world.scripts.get(&key(&name.text)) else {
        return Ok(Vec::new());
    };
    let Some(parse) = view.parse(file) else {
        return Ok(Vec::new());
    };
    let root = parse.syntax();
    let callable = byte
        .try_into()
        .ok()
        .filter(|offset| *offset <= root.text_range().end())
        .and_then(|offset| {
            let tokens = root.token_at_offset(offset);
            // Check both sides to retain inclusive callable boundaries at the cursor.
            [tokens.clone().left_biased(), tokens.right_biased()]
                .into_iter()
                .flatten()
                .filter_map(|token| token.parent())
                .flat_map(|parent| parent.ancestors())
                .find(|node| {
                    matches!(
                        node.kind(),
                        SyntaxKind::FunctionDecl | SyntaxKind::EventDecl
                    )
                })
        });
    let owner = callable.as_ref().and_then(|node| {
        facts.script.members.iter().find(|member| {
            let at = span(file, node);
            at.range.start <= member.span.range.start && member.span.range.end <= at.range.end
        })
    });
    let context_global = owner
        .is_some_and(|member| matches!(member.kind, HirMemberKind::Function { global: true, .. }));
    let mut collector = CandidateCollector::new(world, prefix, cancelled);
    let kind = receiver.map(ExpressionFact::receiver_kind);
    let globals_only = kind == Some(ReceiverKind::Script) || (kind.is_none() && context_global);
    let receiver = receiver.map(|fact| &fact.ty);
    if let Some(receiver @ Type::Array(_)) = receiver {
        for candidate in crate::intrinsics::intrinsic_candidates(receiver, prefix) {
            collector
                .names
                .insert(key(symbol_name(&candidate.symbol)), vec![candidate]);
        }
        checkpoint(cancelled)?;
        return Ok(collector.names.into_values().flatten().collect());
    }
    if receiver.is_none() {
        collector.collect_locals(file, facts, &root, owner, byte)?;
    }
    let receiver_name = match receiver {
        Some(Type::Script(name)) => name.as_str(),
        None => &current.name,
        _ => return Ok(Vec::new()),
    };
    let state = callable
        .as_ref()
        .and_then(|node| enclosing_name(node, SyntaxKind::StateDecl, "state"));
    collector.collect_members(receiver_name, state.as_deref(), kind, globals_only)?;
    if receiver.is_none() {
        let imports = view
            .declarations(file)
            .expect("semantic source files retain declaration inputs");
        collector.collect_globals(&imports)?;
    }
    if !globals_only {
        for candidate in
            crate::intrinsics::intrinsic_candidates(&Type::Script(receiver_name.into()), prefix)
        {
            collector
                .names
                .entry(key(symbol_name(&candidate.symbol)))
                .or_insert_with(|| vec![candidate]);
        }
    }
    checkpoint(cancelled)?;
    Ok(collector.names.into_values().flatten().collect())
}

/// Candidate identity and cancellation are shared across completion lookup priorities.
struct CandidateCollector<'a> {
    world: &'a World,
    prefix: &'a str,
    indexed_prefix: String,
    names: BTreeMap<String, Vec<crate::CompletionCandidate>>,
    cancellation: Cancellation<'a>,
}

impl<'a> CandidateCollector<'a> {
    fn new(world: &'a World, prefix: &'a str, cancelled: &'a dyn Fn() -> bool) -> Self {
        Self {
            world,
            prefix,
            indexed_prefix: key(prefix),
            names: BTreeMap::new(),
            cancellation: Cancellation::new(cancelled),
        }
    }

    /// Collect locals using the shared shadowing map and cancellation batches.
    fn collect_locals(
        &mut self,
        file: FileId,
        facts: &AnalyzedFile,
        root: &SyntaxNode,
        owner: Option<&MemberFact>,
        byte: usize,
    ) -> Result<(), AnalysisCancelled> {
        for declaration in &facts.script.declarations {
            self.cancellation.check()?;
            let name_key = key(symbol_name(&declaration.symbol));
            if !name_key.starts_with(&self.indexed_prefix) {
                continue;
            }
            let (Symbol::Local {
                owner: local_owner, ..
            }
            | Symbol::Parameter {
                owner: local_owner, ..
            }) = &declaration.symbol
            else {
                continue;
            };
            if !owner.is_some_and(|item| &item.symbol == local_owner.as_ref())
                || declaration.span.range.start > byte
            {
                continue;
            }
            if matches!(declaration.symbol, Symbol::Local { .. }) {
                let block = declaration
                    .span
                    .range
                    .start
                    .try_into()
                    .ok()
                    .and_then(|offset| {
                        root.token_at_offset(offset)
                            .right_biased()?
                            .parent()?
                            .ancestors()
                            .find(|node| {
                                let at = span(file, node);
                                node.kind() == SyntaxKind::Block
                                    && at.range.start <= declaration.span.range.start
                                    && declaration.span.range.end <= at.range.end
                            })
                    });
                if block.is_some_and(|node| {
                    let at = span(file, &node);
                    byte < at.range.start || byte > at.range.end
                }) {
                    continue;
                }
            }
            self.names.insert(
                name_key,
                matches_prefix(symbol_name(&declaration.symbol), self.prefix)
                    .then(|| crate::CompletionCandidate {
                        symbol: declaration.symbol.clone(),
                        ty: declaration.ty.clone(),
                        definition: Some(declaration.span),
                    })
                    .into_iter()
                    .collect(),
            );
        }
        Ok(())
    }

    /// Collect members using the shared shadowing map and cancellation batches.
    fn collect_members(
        &mut self,
        receiver_name: &str,
        state: Option<&str>,
        receiver: Option<ReceiverKind>,
        globals_only: bool,
    ) -> Result<(), AnalysisCancelled> {
        let mut lineage = Some(key(receiver_name));
        let mut visited = BTreeSet::new();
        let mut possible = BTreeSet::new();
        while let Some(script_key) = lineage {
            self.cancellation.check()?;
            if !visited.insert(script_key.clone()) {
                break;
            }
            let Some(script) = self.world.scripts.get(&script_key) else {
                break;
            };
            for members in [
                &script.members.properties,
                &script.members.fields,
                &script.members.callables,
            ] {
                for (name, _) in prefix_entries(members, &self.indexed_prefix) {
                    self.cancellation.check()?;
                    possible.insert(name.as_str());
                }
            }
            if receiver.is_none() {
                for state in script.states.values() {
                    self.cancellation.check()?;
                    for (name, _) in prefix_entries(state, &self.indexed_prefix) {
                        self.cancellation.check()?;
                        possible.insert(name.as_str());
                    }
                }
            }
            lineage = script.parent.as_ref().map(|parent| key(parent));
        }
        for member_name in possible {
            self.cancellation.check()?;
            if self.names.contains_key(member_name) {
                continue;
            }
            let selected = state.filter(|_| receiver.is_none()).and_then(|state| {
                lookup_state_member(self.world, receiver_name, state, member_name)
            });
            let callable =
                selected.or_else(|| lookup_callable_member(self.world, receiver_name, member_name));
            let ordinary = if globals_only || receiver == Some(ReceiverKind::Parent) {
                None
            } else {
                lookup_member(self.world, receiver_name, member_name, receiver).filter(|(_, m)| {
                    m.kind == super::MemberKind::Property
                        || (m.kind == super::MemberKind::Variable
                            && matches!(receiver, None | Some(ReceiverKind::SelfRef)))
                })
            };
            for (script, member) in ordinary.into_iter().chain(callable.filter(|(_, m)| {
                if globals_only {
                    m.global
                } else {
                    receiver.is_none() || !m.global
                }
            })) {
                let candidate = matches_prefix(&member.name, self.prefix).then(|| {
                    let symbol = if let Some(state) = state.filter(|_| {
                        selected.is_some()
                            && member.kind.namespace() == folio_hir::MemberNamespace::Callable
                    }) {
                        Symbol::StateMember {
                            script: script.name.clone(),
                            state: state.to_owned(),
                            name: member.name.clone(),
                        }
                    } else {
                        Symbol::Member {
                            namespace: member.kind.namespace(),
                            script: script.name.clone(),
                            name: member.name.clone(),
                        }
                    };
                    crate::CompletionCandidate {
                        symbol,
                        ty: member.ty.clone(),
                        definition: member.definition,
                    }
                });
                self.names
                    .entry(member_name.to_owned())
                    .or_default()
                    .extend(candidate);
            }
        }
        Ok(())
    }

    /// Collect globals using the shared shadowing map and cancellation batches.
    fn collect_globals(&mut self, imports: &[Declaration]) -> Result<(), AnalysisCancelled> {
        for (script_key, script) in prefix_entries(&self.world.scripts, &self.indexed_prefix) {
            self.cancellation.check()?;
            self.names.entry(script_key.clone()).or_insert_with(|| {
                matches_prefix(&script.name, self.prefix)
                    .then(|| crate::CompletionCandidate {
                        symbol: Symbol::Script(script.name.clone()),
                        ty: Type::Script(script.name.clone()),
                        definition: script.definition,
                    })
                    .into_iter()
                    .collect()
            });
        }
        let mut imported: BTreeMap<String, Vec<(&ScriptInfo, &MemberInfo)>> = BTreeMap::new();
        for declaration in imports {
            self.cancellation.check()?;
            let Declaration::Import { name: import } = declaration else {
                continue;
            };
            let mut lineage = Some(key(import));
            let mut visited = BTreeSet::new();
            let mut member_names = BTreeSet::new();
            while let Some(script_key) = lineage {
                self.cancellation.check()?;
                if !visited.insert(script_key.clone()) {
                    break;
                }
                let Some(script) = self.world.scripts.get(&script_key) else {
                    break;
                };
                for (name, _) in prefix_entries(&script.members.callables, &self.indexed_prefix) {
                    self.cancellation.check()?;
                    member_names.insert(name.as_str());
                }
                lineage = script.parent.as_ref().map(|parent| key(parent));
            }
            for member_name in member_names {
                self.cancellation.check()?;
                if let Some((owner, member)) =
                    lookup_callable_member(self.world, import, member_name)
                    && member.global
                {
                    imported
                        .entry(member_name.to_owned())
                        .or_default()
                        .push((owner, member));
                }
            }
        }
        for (name_key, items) in imported {
            self.cancellation.check()?;
            if let [(owner, member)] = items.as_slice() {
                self.names.entry(name_key).or_insert_with(|| {
                    matches_prefix(&member.name, self.prefix)
                        .then(|| crate::CompletionCandidate {
                            symbol: Symbol::Member {
                                namespace: member.kind.namespace(),
                                script: owner.name.clone(),
                                name: member.name.clone(),
                            },
                            ty: member.ty.clone(),
                            definition: member.definition,
                        })
                        .into_iter()
                        .collect()
                });
            }
        }
        Ok(())
    }
}

/// Normalized keys place every prefix match in one contiguous ordered range.
fn prefix_entries<'a, T>(
    entries: &'a BTreeMap<String, T>,
    prefix: &'a str,
) -> impl Iterator<Item = (&'a String, &'a T)> {
    use std::ops::Bound::{Included, Unbounded};
    entries
        .range::<str, _>((Included(prefix), Unbounded))
        .take_while(move |(name, _)| name.starts_with(prefix))
}

fn matches_prefix(name: &str, prefix: &str) -> bool {
    name.get(..prefix.len())
        .is_some_and(|start| start.eq_ignore_ascii_case(prefix))
}

fn checkpoint(cancelled: &dyn Fn() -> bool) -> Result<(), AnalysisCancelled> {
    if cancelled() {
        Err(AnalysisCancelled)
    } else {
        Ok(())
    }
}

/// Check the adapter's cancellation predicate once per batch of inspected entries.
struct Cancellation<'a> {
    cancelled: &'a dyn Fn() -> bool,
    remaining: u8,
}

impl<'a> Cancellation<'a> {
    fn new(cancelled: &'a dyn Fn() -> bool) -> Self {
        Self {
            cancelled,
            remaining: 0,
        }
    }

    fn check(&mut self) -> Result<(), AnalysisCancelled> {
        if self.remaining == 0 {
            checkpoint(self.cancelled)?;
            self.remaining = 63;
        } else {
            self.remaining -= 1;
        }
        Ok(())
    }
}

fn symbol_name(symbol: &Symbol) -> &str {
    match symbol {
        Symbol::ParentReceiver { .. } => "Parent",
        Symbol::Script(name)
        | Symbol::Intrinsic { name }
        | Symbol::Member { name, .. }
        | Symbol::StateMember { name, .. }
        | Symbol::PropertyAccessor { name, .. }
        | Symbol::Parameter { name, .. }
        | Symbol::Local { name, .. } => name,
    }
}

#[cfg(test)]
mod tests;
