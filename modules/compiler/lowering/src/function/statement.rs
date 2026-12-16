//! Statement control flow and single-evaluation assignment places.
use folio_hir::{Place as BoundPlace, StmtId};
use folio_mir::Terminator;

use super::{
    BinaryOperator, Decision, ExprId, ExpressionFact, ExpressionKind, FunctionLowerer, Op, Outcome,
    SlotId, SourceSpan, Statement, Type, Value, binary_op, literal,
};

/// The address of a place after evaluating its receiver and index, if any.
pub(super) enum Place {
    Slot(SlotId),
    Constant(Value),
    Property { name: String, receiver: Value },
    Array { array: Value, index: Value },
}

impl FunctionLowerer<'_> {
    pub(super) fn statements(&mut self, statements: &[StmtId]) {
        let mut remaining = statements.iter().copied();
        while let Some(id) = remaining.next() {
            if self.interrupted || (self.layout.cancelled)() {
                self.interrupted = true;
                return;
            }
            if !self.flow.is_open() {
                self.check_tail(std::iter::once(id).chain(remaining));
                return;
            }
            self.statement(&self.body[id]);
        }
    }

    /// Unreachable source still has to obey target rules. Use the same lowering
    /// in a detached graph so it cannot add slots or edges to the live function.
    fn check_tail(&mut self, statements: impl Iterator<Item = StmtId>) {
        let live = std::mem::take(&mut self.flow);
        let locals = self.function.locals.len();
        let decisions = self.decisions.len();
        for id in statements {
            if self.interrupted || (self.layout.cancelled)() {
                self.interrupted = true;
                break;
            }
            if !self.flow.is_open() {
                let entry = self.flow.reserve();
                self.flow.enter(entry);
            }
            self.statement(&self.body[id]);
        }
        self.flow = live;
        self.decisions.truncate(decisions);
        self.slots
            .retain(|_, slot| !matches!(slot, SlotId::Local(index) if *index >= locals));
        for local in self.function.locals.drain(locals..) {
            self.used_names.remove(&local.name.to_lowercase());
        }
    }

    fn statement(&mut self, statement: &Statement) {
        match statement {
            Statement::Return { span, value } => {
                let result = if let Some(id) = value {
                    let Some(value) = self.expr(*id) else { return };
                    value
                } else {
                    Value::None
                };
                self.flow.terminate(Terminator::Return(result), *span);
            },
            Statement::Variable { declaration, value } => {
                if let Some(slot) =
                    self.declare_local(&declaration.symbol, &declaration.ty, declaration.span)
                    && let Some(id) = value
                    && let Some(value) = self.expr(*id)
                {
                    self.emit(Op::Assign(slot, value), declaration.span);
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
                // Allocate a merge only for branches that can still fall through.
                let mut merge = None;
                for (test, branch) in std::iter::once((*condition, then_branch))
                    .chain(else_if.iter().map(|(id, body)| (*id, body)))
                {
                    let Some(value) = self.expr(test) else { return };
                    let selected = self.flow.reserve();
                    let otherwise = self.flow.reserve();
                    self.flow.terminate(
                        Terminator::Branch {
                            condition: value,
                            when_true: selected,
                            when_false: otherwise,
                        },
                        self.body[test].span,
                    );
                    self.flow.enter(selected);
                    self.statements(branch);
                    if self.flow.is_open() {
                        let join = *merge.get_or_insert_with(|| self.flow.reserve());
                        self.flow.terminate(Terminator::Goto(join), *span);
                    }
                    self.flow.enter(otherwise);
                }
                self.statements(else_branch);
                if let Some(join) = merge {
                    if self.flow.is_open() {
                        self.flow.terminate(Terminator::Goto(join), *span);
                    }
                    self.flow.enter(join);
                }
            },
            Statement::While {
                span,
                condition,
                body,
            } => {
                let header = self.flow.loop_header(*span);
                let Some(test) = self.expr(*condition) else {
                    return;
                };
                let selected = self.flow.reserve();
                let end = self.flow.reserve();
                self.flow.terminate(
                    Terminator::Branch {
                        condition: test,
                        when_true: selected,
                        when_false: end,
                    },
                    self.body[*condition].span,
                );
                self.flow.enter(selected);
                self.statements(body);
                if self.flow.is_open() {
                    self.flow.terminate(Terminator::Goto(header), *span);
                }
                self.flow.enter(end);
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
                        dest,
                        left: prior,
                        right: result,
                    },
                    span,
                );
                result = Value::Slot(dest);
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
            Place::Constant(_) => self.issue(
                "lowering.invalid-target",
                "constant cannot be assigned",
                span,
            ),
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
            BoundPlace::Frame => self.slots.get(&binding.symbol).copied().map(Place::Slot),
            BoundPlace::Field | BoundPlace::AutoProperty { read_only: false } => self
                .layout
                .storage
                .get(&binding.symbol)
                .copied()
                .map(Place::Slot),
            BoundPlace::AutoProperty { read_only: true } if !writing => {
                let member = self.layout.constants.get(&binding.symbol)?;
                let value = literal(member.initial_literal.as_deref()?, &member.ty)?;
                Some(Place::Constant(value))
            },
            BoundPlace::Property { receiver } => {
                let receiver = match receiver {
                    Some(id) if writing => self.captured_expr(*id)?,
                    Some(id) => self.expr(*id)?,
                    None => Value::Slot(SlotId::SelfRef),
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
            Place::Slot(slot) => Value::Slot(*slot),
            Place::Constant(value) => value.clone(),
            Place::Property { name, receiver } => {
                let dest = self.temp(ty, span)?;
                self.emit(
                    Op::PropertyGet {
                        name: name.clone(),
                        receiver: receiver.clone(),
                        dest,
                    },
                    span,
                );
                Value::Slot(dest)
            },
            Place::Array { array, index } => {
                let dest = self.temp(ty, span)?;
                self.emit(
                    Op::ArrayGet {
                        dest,
                        array: array.clone(),
                        index: index.clone(),
                    },
                    span,
                );
                Value::Slot(dest)
            },
        })
    }
}
