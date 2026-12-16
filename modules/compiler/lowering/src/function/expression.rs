//! Expression lowering with source-order captures and conversions.
use folio_hir::{MemberNamespace, UnaryOperator};
use folio_mir::{SlotId, Terminator};

use super::{
    BinaryOperator, Decision, ExprId, ExpressionFact, ExpressionKind, FunctionLowerer, Op, Outcome,
    Symbol, Type, UnaryOp, Value, binary_op, literal, target_type,
};

impl FunctionLowerer<'_> {
    /// Lower the expression and apply its contextual conversion.
    pub(super) fn captured_expr(&mut self, id: ExprId) -> Option<Value> {
        let value = self.expr(id)?;
        let expr = &self.body[id];
        self.capture(value, expr.result_type(), expr.span)
    }

    pub(super) fn expr(&mut self, id: ExprId) -> Option<Value> {
        if self.interrupted || (self.layout.cancelled)() {
            self.interrupted = true;
            return None;
        }
        let expr = &self.body[id];
        let value = match &expr.kind {
            ExpressionKind::Missing => {
                self.issue(
                    "lowering.invalid-expression",
                    "cannot emit an erroneous expression",
                    expr.span,
                );
                return None;
            },
            ExpressionKind::Literal(text) => {
                if let Some(value) = literal(text, &expr.ty) {
                    value
                } else {
                    self.issue(
                        "target.invalid-literal",
                        "literal cannot be represented by target",
                        expr.span,
                    );
                    return None;
                }
            },
            ExpressionKind::Reference(_) | ExpressionKind::Member { .. } => {
                self.reference_expression(expr)?
            },
            ExpressionKind::Place(_) => {
                let Some(place) = self.evaluate_place(expr, false) else {
                    self.issue(
                        "lowering.invalid-place",
                        "storage reference is incomplete",
                        expr.span,
                    );
                    return None;
                };
                self.read_place(&place, &expr.ty, expr.span)?
            },
            ExpressionKind::Parenthesized(inner) => self.expr(*inner)?,
            ExpressionKind::Unary { operator, operand } => {
                self.unary_expression(expr, *operator, *operand)?
            },
            ExpressionKind::Binary {
                operator,
                left,
                right,
            } if matches!(operator, BinaryOperator::And | BinaryOperator::Or) => {
                self.short_circuit_expression(expr, *operator, *left, *right)?
            },
            ExpressionKind::Binary {
                operator,
                left,
                right,
            } => self.binary_expression(expr, *operator, *left, *right)?,
            ExpressionKind::Cast { value, target } => {
                let value = self.expr(*value)?;
                if target_type(target).is_none() {
                    self.issue(
                        "target.cast-type",
                        "cast target cannot be represented",
                        expr.span,
                    );
                    return None;
                }
                let dest = self.temp(target, expr.span)?;
                self.emit(Op::Cast(dest, value), expr.span);
                Value::Slot(dest)
            },
            ExpressionKind::ArrayLength { array, .. } => {
                let array = self.expr(*array)?;
                let dest = self.temp(&Type::Int, expr.span)?;
                self.emit(Op::ArrayLength { dest, array }, expr.span);
                Value::Slot(dest)
            },
            ExpressionKind::NewArray {
                element_type,
                length,
            } => self.array_expression(expr, element_type, &self.body[*length])?,
            ExpressionKind::Call {
                target,
                arguments,
                parameter_defaults,
                ..
            } => {
                let Some(target) = target else {
                    self.issue("lowering.unbound-call", "call target is unbound", expr.span);
                    return None;
                };
                self.call(expr, target, arguments, parameter_defaults)?
            },
        };
        self.convert_expression(expr, value)
    }

    /// Apply the conversion recorded by semantic analysis after evaluating the value.
    fn convert_expression(&mut self, expr: &ExpressionFact, value: Value) -> Option<Value> {
        if let Some(target) = &expr.conversion {
            if target_type(target).is_none() {
                self.issue(
                    "target.conversion-type",
                    "conversion target cannot be represented",
                    expr.span,
                );
                return None;
            }
            let dest = self.temp(target, expr.span)?;
            self.emit(Op::Cast(dest, value), expr.span);
            self.decisions.push(Decision {
                feature: "implicit-conversion",
                outcome: Outcome::Lowered {
                    rule: "explicit-cast",
                },
                source: expr.span,
            });
            Some(Value::Slot(dest))
        } else {
            Some(value)
        }
    }

    /// Lower the unary expression while retaining its source mapping.
    fn unary_expression(
        &mut self,
        expr: &ExpressionFact,
        operator: UnaryOperator,
        operand: ExprId,
    ) -> Option<Value> {
        Some({
            if operator == UnaryOperator::Positive {
                self.decisions.push(Decision {
                    feature: "unary-plus",
                    outcome: Outcome::Lowered { rule: "identity" },
                    source: expr.span,
                });
            }
            let signed_literal = if operator == UnaryOperator::Negative && expr.ty == Type::Int {
                match &self.body[operand].kind {
                    ExpressionKind::Literal(text) => {
                        let Some(value) =
                            folio_hir::decode_integer_literal(&format!("-{}", text.trim()))
                        else {
                            // An invalid signed literal must not fall back to runtime
                            // negation of a separately accepted unsigned hex pattern.
                            self.issue(
                                "target.invalid-literal",
                                "signed integer literal cannot be represented by target",
                                expr.span,
                            );
                            return None;
                        };
                        Some(value)
                    },
                    _ => None,
                }
            } else {
                None
            };
            if let Some(value) = signed_literal {
                Value::Int(value)
            } else {
                let value = self.expr(operand)?;
                if operator == UnaryOperator::Positive {
                    value
                } else {
                    let op = match (operator, &expr.ty) {
                        (UnaryOperator::Negative, Type::Int) => UnaryOp::NegInt,
                        (UnaryOperator::Negative, Type::Float) => UnaryOp::NegFloat,
                        (UnaryOperator::Not, Type::Bool) => UnaryOp::Not,
                        _ => {
                            self.issue(
                                "target.unary-operator",
                                format!("unsupported unary operator {operator:?}"),
                                expr.span,
                            );
                            return None;
                        },
                    };
                    let dest = self.temp(&expr.ty, expr.span)?;
                    self.emit(
                        Op::Unary {
                            operator: op,
                            dest,
                            value,
                        },
                        expr.span,
                    );
                    Value::Slot(dest)
                }
            }
        })
    }

    /// Lower the short circuit expression while retaining its source mapping.
    fn short_circuit_expression(
        &mut self,
        expr: &ExpressionFact,
        operator: BinaryOperator,
        left: ExprId,
        right: ExprId,
    ) -> Option<Value> {
        Some({
            let dest = self.temp(&Type::Bool, expr.span)?;
            let left_value = self.expr(left)?;
            self.emit(Op::Assign(dest, left_value), self.body[left].span);
            let right_block = self.flow.reserve();
            let end = self.flow.reserve();
            let (when_true, when_false) = if operator == BinaryOperator::Or {
                (end, right_block)
            } else {
                (right_block, end)
            };
            self.flow.terminate(
                Terminator::Branch {
                    condition: Value::Slot(dest),
                    when_true,
                    when_false,
                },
                expr.span,
            );
            self.flow.enter(right_block);
            let right_value = self.expr(right)?;
            self.emit(Op::Assign(dest, right_value), self.body[right].span);
            self.flow.terminate(Terminator::Goto(end), expr.span);
            self.flow.enter(end);
            self.decisions.push(Decision {
                feature: "short-circuit-boolean",
                outcome: Outcome::Lowered {
                    rule: "conditional-branch",
                },
                source: expr.span,
            });
            Value::Slot(dest)
        })
    }

    /// Lower the binary expression while retaining its source mapping.
    fn binary_expression(
        &mut self,
        expr: &ExpressionFact,
        operator: BinaryOperator,
        left: ExprId,
        right: ExprId,
    ) -> Option<Value> {
        Some({
            let left_value = self.expr(left)?;
            let operand_ty = self.body[left].result_type();
            let left_value = self.capture(left_value, operand_ty, self.body[left].span)?;
            let right_value = self.expr(right)?;
            let Some(op) = binary_op(operator, operand_ty) else {
                self.issue(
                    "target.binary-operator",
                    format!("unsupported binary operator {operator:?}"),
                    expr.span,
                );
                return None;
            };
            let dest = self.temp(&expr.ty, expr.span)?;
            self.emit(
                Op::Binary {
                    operator: op,
                    dest,
                    left: left_value,
                    right: right_value,
                },
                expr.span,
            );
            if operator == BinaryOperator::NotEqual {
                let inverted = self.temp(&Type::Bool, expr.span)?;
                self.emit(
                    Op::Unary {
                        operator: UnaryOp::Not,
                        dest: inverted,
                        value: Value::Slot(dest),
                    },
                    expr.span,
                );
                Value::Slot(inverted)
            } else {
                Value::Slot(dest)
            }
        })
    }

    /// Lower the array expression while retaining its source mapping.
    fn array_expression(
        &mut self,
        expr: &ExpressionFact,
        element_type: &Type,
        length: &ExpressionFact,
    ) -> Option<Value> {
        Some({
            if target_type(element_type).is_none() {
                self.issue(
                    "target.array-element",
                    "array element type cannot be represented",
                    expr.span,
                );
                return None;
            }
            let Some(Value::Int(size)) = (match &length.kind {
                ExpressionKind::Literal(text) => literal(text, &Type::Int),
                _ => None,
            }) else {
                self.issue(
                    "target.array-size",
                    "Skyrim array length must be an integer literal",
                    length.span,
                );
                return None;
            };
            if size < 1 || u32::try_from(size).is_ok_and(|size| size > self.target.max_array_length)
            {
                self.issue(
                    "target.array-size",
                    format!(
                        "Skyrim array length must be between 1 and {}",
                        self.target.max_array_length
                    ),
                    length.span,
                );
                return None;
            }
            let dest = self.temp(&expr.ty, expr.span)?;
            self.emit(
                Op::ArrayCreate {
                    dest,
                    length: Value::Int(size),
                },
                expr.span,
            );
            Value::Slot(dest)
        })
    }

    /// Lower the reference expression while retaining its source mapping.
    fn reference_expression(&mut self, expr: &ExpressionFact) -> Option<Value> {
        let (code, message) = match expr.binding.as_ref().map(|binding| &binding.symbol) {
            Some(Symbol::Script(_)) if !expr.is_script_qualifier() => {
                return Some(Value::Slot(SlotId::SelfRef));
            },
            Some(Symbol::ParentReceiver { .. }) => (
                "lowering.parent-value",
                "Parent is only a function call receiver",
            ),
            Some(
                Symbol::Member {
                    namespace: MemberNamespace::Callable,
                    ..
                }
                | Symbol::StateMember { .. }
                | Symbol::Intrinsic { .. },
            ) => (
                "lowering.function-value",
                "function is not a first-class value",
            ),
            _ => (
                "lowering.unbound-reference",
                "reference must name a resolved value",
            ),
        };
        self.issue(code, message, expr.span);
        None
    }
}
