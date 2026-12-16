//! Statement control flow and single-evaluation assignment places.
use folio_hir::Place as BoundPlace;

use super::{
    BinaryOperator, Decision, ExprId, ExpressionFact, ExpressionKind, FunctionLowerer, Op, Outcome,
    SourceSpan, Statement, Type, Value, binary_op, literal,
};

/// A writable location whose receiver and index have already been evaluated.
pub(super) enum Place {
    Slot(Value),
    Property { name: String, receiver: Value },
    Array { array: Value, index: Value },
}

impl FunctionLowerer<'_> {
    pub(super) fn statement(&mut self, statement: &Statement) {
        match statement {
            Statement::Return { span, value } => {
                let value = if let Some(value) = value {
                    let Some(value) = self.expr(*value) else {
                        return;
                    };
                    value
                } else {
                    Value::None
                };
                self.emit(Op::Return(value), *span);
            },
            Statement::Variable { declaration, value } => {
                if let Some(slot) =
                    self.slot(&declaration.symbol, &declaration.ty, declaration.span)
                    && let Some(value) = value.as_ref().and_then(|value| self.expr(*value))
                {
                    self.emit(Op::Assign(Value::Identifier(slot), value), declaration.span);
                }
            },
            Statement::Assignment {
                span,
                target,
                value,
                compound,
            } => self.assignment(*span, &self.body[*target], *value, *compound),
            Statement::Expression(value) => {
                let _ = self.expr(*value);
            },
            Statement::If {
                span,
                condition,
                then_branch,
                else_if,
                else_branch,
            } => {
                let end = self.label();
                let mut branches = Vec::with_capacity(1 + else_if.len());
                branches.push((condition, then_branch));
                branches.extend(else_if.iter().map(|(test, body)| (test, body)));
                for (test, body) in branches {
                    let next = self.label();
                    if let Some(value) = self.expr(*test) {
                        self.emit(
                            Op::JumpIf {
                                when_true: false,
                                condition: value,
                                target: next,
                            },
                            self.body[*test].span,
                        );
                    }
                    for stmt in body {
                        self.statement(&self.body[*stmt]);
                    }
                    self.emit(Op::Jump(end), *span);
                    self.emit(Op::Label(next), *span);
                }
                for stmt in else_branch {
                    self.statement(&self.body[*stmt]);
                }
                self.emit(Op::Label(end), *span);
            },
            Statement::While {
                span,
                condition,
                body,
            } => {
                let start = self.label();
                let end = self.label();
                self.emit(Op::Label(start), *span);
                if let Some(value) = self.expr(*condition) {
                    self.emit(
                        Op::JumpIf {
                            when_true: false,
                            condition: value,
                            target: end,
                        },
                        self.body[*condition].span,
                    );
                }
                for stmt in body {
                    self.statement(&self.body[*stmt]);
                }
                self.emit(Op::Jump(start), *span);
                self.emit(Op::Label(end), *span);
            },
            Statement::Error(span) => self.issue(
                "lowering.invalid-statement",
                "cannot emit an erroneous statement",
                *span,
            ),
        }
    }

    fn assignment(
        &mut self,
        span: SourceSpan,
        target: &ExpressionFact,
        value: ExprId,
        compound: Option<BinaryOperator>,
    ) {
        let place = self.evaluate_place(target, true);
        let Some(place) = place else {
            self.issue(
                "lowering.invalid-target",
                "assignment target is not representable",
                span,
            );
            return;
        };
        let prior = if compound.is_none() {
            None
        } else {
            let Some(read) = self
                .read_place(&place, &target.ty, span)
                .and_then(|read| self.capture(read, &target.ty, span))
            else {
                return;
            };
            Some(read)
        };
        let Some(mut result) = self.expr(value) else {
            return;
        };
        if let (Some(prior), Some(operator)) = (prior, compound) {
            let Some(dest) = self.temp(&target.ty, target.span) else {
                return;
            };
            if let Some(binary) = binary_op(operator, &target.ty) {
                self.emit(
                    Op::Binary {
                        operator: binary,
                        dest: dest.clone(),
                        left: prior,
                        right: result,
                    },
                    span,
                );
                result = dest;
                self.decisions.push(Decision {
                    feature: "compound-assignment",
                    outcome: Outcome::Lowered {
                        rule: "read-compute-write",
                    },
                    source: span,
                });
            } else {
                self.issue(
                    "target.compound-operator",
                    format!("unsupported compound operator {operator:?}"),
                    span,
                );
                return;
            }
        }
        match place {
            Place::Slot(dest) => self.emit(Op::Assign(dest, result), span),
            Place::Property { name, receiver } => self.emit(
                Op::PropertySet {
                    name,
                    receiver,
                    value: result,
                },
                span,
            ),
            Place::Array { array, index } => self.emit(
                Op::ArraySet {
                    array,
                    index,
                    value: result,
                },
                span,
            ),
        }
    }

    /// Evaluate each address component once, before later effects can change it.
    pub(super) fn evaluate_place(
        &mut self,
        target: &ExpressionFact,
        writing: bool,
    ) -> Option<Place> {
        let ExpressionKind::Place(place) = &target.kind else {
            return None;
        };
        let span = target.span;
        if let BoundPlace::Element { array, index } = place {
            let array = self.captured_expr(*array)?;
            let index = if writing {
                self.captured_expr(*index)?
            } else {
                self.expr(*index)?
            };
            return Some(Place::Array { array, index });
        }
        let binding = target.binding.as_ref()?;
        match place {
            BoundPlace::Frame => self
                .slot(&binding.symbol, &target.ty, span)
                .map(|name| Place::Slot(Value::Identifier(name))),
            BoundPlace::Field => Some(Place::Slot(Value::Identifier(
                super::member_name(&binding.symbol)?.to_owned(),
            ))),
            BoundPlace::AutoProperty { read_only: false } => {
                let name = super::member_name(&binding.symbol)?;
                Some(Place::Slot(Value::Identifier(format!("::{name}_var"))))
            },
            BoundPlace::AutoProperty { read_only: true } if !writing => {
                let member = self.layout.constants.get(&binding.symbol)?;
                let value = literal(member.initial_literal.as_deref()?, &member.ty)?;
                Some(Place::Slot(value))
            },
            BoundPlace::Property { receiver } => {
                let receiver = match receiver {
                    Some(id) if writing => self.captured_expr(*id)?,
                    Some(id) => self.expr(*id)?,
                    None => Value::Identifier("self".into()),
                };
                Some(Place::Property {
                    name: super::member_name(&binding.symbol)?.to_owned(),
                    receiver,
                })
            },
            BoundPlace::Element { .. } | BoundPlace::AutoProperty { read_only: true } => None,
        }
    }

    pub(super) fn read_place(
        &mut self,
        place: &Place,
        ty: &Type,
        span: SourceSpan,
    ) -> Option<Value> {
        Some(match place {
            Place::Slot(value) => value.clone(),
            Place::Property { name, receiver } => {
                let dest = self.temp(ty, span)?;
                self.emit(
                    Op::PropertyGet {
                        name: name.clone(),
                        receiver: receiver.clone(),
                        dest: dest.clone(),
                    },
                    span,
                );
                dest
            },
            Place::Array { array, index } => {
                let dest = self.temp(ty, span)?;
                self.emit(
                    Op::ArrayGet {
                        dest: dest.clone(),
                        array: array.clone(),
                        index: index.clone(),
                    },
                    span,
                );
                dest
            },
        })
    }
}
