//! Source-mapped fixtures shared by the lowering unit and public API tests.
use folio_hir::{
    Argument, Binding, Body, BodyNodes, CallTarget, Dispatch, ExprId, ExpressionFact,
    ExpressionKind, MemberFact, MemberId, MemberKind, MemberNamespace, NameRef, Place, Script,
    Statement, Symbol, Type,
};
use folio_source::{FileId, SourceSpan, TextRange};

pub(super) const SCRIPT: &str = "Example";

pub(super) fn at() -> SourceSpan {
    SourceSpan {
        file: FileId(4),
        range: TextRange { start: 12, end: 18 },
    }
}

pub(super) fn name(text: &str) -> NameRef {
    NameRef {
        text: text.into(),
        span: at(),
    }
}

pub(super) fn symbol(namespace: MemberNamespace, text: &str) -> Symbol {
    Symbol::Member {
        namespace,
        script: SCRIPT.into(),
        name: text.into(),
    }
}

pub(super) fn callable(text: &str, ty: Type, native: bool) -> MemberFact {
    MemberFact {
        symbol: symbol(MemberNamespace::Callable, text),
        kind: MemberKind::Function {
            event: false,
            global: false,
            native,
        },
        ty,
        parameters: vec![],
        flags: vec![],
        initial_literal: None,
        span: at(),
    }
}

pub(super) fn script(members: Vec<MemberFact>) -> Script {
    Script {
        name: Some(name(SCRIPT)),
        members,
        ..Default::default()
    }
}

pub(super) fn argument(value: ExprId, parameter: usize, label: Option<&str>) -> Argument {
    Argument {
        value,
        label: label.map(name),
        parameter: Some(parameter),
    }
}

#[derive(Default)]
pub(super) struct TestBody {
    pub(super) nodes: BodyNodes,
}

impl TestBody {
    pub(super) fn expr(&mut self, ty: Type, kind: ExpressionKind) -> ExprId {
        self.nodes.push_expr(ExpressionFact {
            span: at(),
            ty,
            binding: None,
            conversion: None,
            kind,
        })
    }

    pub(super) fn literal(&mut self, ty: Type, text: impl ToString + Copy) -> ExprId {
        self.expr(ty, ExpressionKind::Literal(text.to_string()))
    }

    pub(super) fn bound(
        &mut self,
        text: &str,
        ty: Type,
        kind: ExpressionKind,
        symbol: Symbol,
    ) -> ExprId {
        let id = self.expr(ty, kind);
        self.nodes[id].binding = Some(Binding {
            name: name(text),
            symbol,
            definition: None,
        });
        id
    }

    pub(super) fn field(&mut self, text: &str, ty: Type) -> ExprId {
        self.bound(
            text,
            ty,
            ExpressionKind::Place(Place::Field),
            symbol(MemberNamespace::Variable, text),
        )
    }

    /// Arguments stay in source order. Each parameter slot carries its own type and applied default.
    pub(super) fn method(
        &mut self,
        text: &str,
        ty: Type,
        arguments: Vec<Argument>,
        slots: &[(Type, Option<&str>)],
    ) -> ExprId {
        let callee = self.bound(
            text,
            ty.clone(),
            ExpressionKind::Reference(name(text)),
            symbol(MemberNamespace::Callable, text),
        );
        let target = CallTarget {
            name: text.into(),
            dispatch: Dispatch::Method { receiver: None },
            parameters: slots.iter().map(|(ty, _)| ty.clone()).collect(),
        };
        let parameter_defaults = slots
            .iter()
            .map(|(ty, literal)| literal.map(|value| (ty.clone(), value.into())))
            .collect();
        self.expr(
            ty,
            ExpressionKind::Call {
                callee,
                target: Some(target),
                arguments,
                parameter_defaults,
            },
        )
    }

    pub(super) fn define(
        mut self,
        source: &mut Script,
        member: MemberFact,
        statements: Vec<Statement>,
    ) {
        let entry = statements
            .into_iter()
            .map(|stmt| self.nodes.push_stmt(stmt))
            .collect();
        source.bodies.push(Body {
            member: MemberId(source.members.len()),
            nodes: self.nodes,
            entry,
        });
        source.members.push(member);
    }

    pub(super) fn program(self, statements: Vec<Statement>, return_type: Type) -> Script {
        let mut source = script(vec![]);
        self.define(&mut source, callable("Use", return_type, false), statements);
        source
    }

    pub(super) fn returns(self, value: ExprId) -> Script {
        let return_type = self.nodes[value].result_type().clone();
        self.program(
            vec![Statement::Return {
                span: at(),
                value: Some(value),
            }],
            return_type,
        )
    }
}
