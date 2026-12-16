//! Lower checked dispatch and preserve source evaluation order before binding slots.
use folio_hir::{Argument, CallTarget, Dispatch, Place};

use super::{ExprId, ExpressionFact, ExpressionKind, FunctionLowerer, Op, Type, Value, literal};

impl FunctionLowerer<'_> {
    /// Only a field read can be invalidated by a later argument. A getter or call
    /// may re-enter this object even when no writes are visible in the caller.
    fn may_call(&self, id: ExprId) -> bool {
        match &self.body[id].kind {
            ExpressionKind::Call { .. } | ExpressionKind::Place(Place::Property { .. }) => true,
            ExpressionKind::Binary { left, right, .. }
            | ExpressionKind::Place(Place::Element {
                array: left,
                index: right,
            }) => self.may_call(*left) || self.may_call(*right),
            ExpressionKind::Parenthesized(value)
            | ExpressionKind::Cast { value, .. }
            | ExpressionKind::Unary { operand: value, .. }
            | ExpressionKind::ArrayLength { array: value, .. }
            | ExpressionKind::NewArray { length: value, .. } => self.may_call(*value),
            ExpressionKind::Literal(_)
            | ExpressionKind::Place(Place::Field | Place::Frame | Place::AutoProperty { .. })
            | ExpressionKind::Reference(_)
            | ExpressionKind::Member { .. }
            | ExpressionKind::Missing => false,
        }
    }

    fn call_operand(&mut self, id: ExprId, later_effect: bool) -> Option<Value> {
        let value = self.expr(id)?;
        if !later_effect {
            return Some(value);
        }
        let mut expr = &self.body[id];
        while let ExpressionKind::Parenthesized(inner) = expr.kind {
            expr = &self.body[inner];
        }
        if matches!(
            expr.kind,
            ExpressionKind::Place(Place::Field | Place::AutoProperty { .. })
        ) {
            self.capture(value, expr.result_type(), expr.span)
        } else {
            Some(value)
        }
    }

    fn call_arguments(
        &mut self,
        expr: &ExpressionFact,
        target: &CallTarget,
        arguments: &[Argument],
        defaults: &[Option<(Type, String)>],
        last_effect: Option<usize>,
    ) -> Option<Vec<Value>> {
        if defaults.len() != target.parameters.len() {
            self.issue(
                "lowering.call-arity",
                "call argument binding is incomplete",
                expr.span,
            );
            return None;
        }
        let mut ordered = vec![None; target.parameters.len()];
        for (index, arg) in arguments.iter().enumerate() {
            let actual = &self.body[arg.value];
            let Some(slot) = arg
                .parameter
                .filter(|&n| n < ordered.len() && ordered[n].is_none() && defaults[n].is_none())
            else {
                self.issue(
                    "lowering.call-binding",
                    "call argument mapping is invalid",
                    actual.span,
                );
                return None;
            };
            if !actual.result_type().same_type(&target.parameters[slot]) {
                self.issue(
                    "lowering.call-type",
                    "argument lacks the required conversion",
                    actual.span,
                );
                return None;
            }
            ordered[slot] =
                Some(self.call_operand(arg.value, last_effect.is_some_and(|last| index < last))?);
        }
        ordered
            .into_iter()
            .enumerate()
            .map(|(slot, value)| {
                if let Some(value) = value {
                    return Some(value);
                }
                let Some((ty, text)) = defaults[slot].as_ref() else {
                    self.issue(
                        "lowering.call-default",
                        "required argument is missing",
                        expr.span,
                    );
                    return None;
                };
                if ty.same_type(&target.parameters[slot])
                    && let Some(default) = literal(text, ty)
                {
                    return Some(default);
                }
                self.issue(
                    "target.call-default",
                    "default argument literal is not representable",
                    expr.span,
                );
                None
            })
            .collect()
    }

    pub(super) fn call(
        &mut self,
        expr: &ExpressionFact,
        target: &CallTarget,
        arguments: &[Argument],
        defaults: &[Option<(Type, String)>],
    ) -> Option<Value> {
        let last_effect = arguments.iter().rposition(|arg| self.may_call(arg.value));
        let receiver = match &target.dispatch {
            Dispatch::Method { receiver: Some(id) } | Dispatch::ArrayFind { array: id, .. } => {
                Some(self.call_operand(*id, last_effect.is_some())?)
            },
            Dispatch::Method { receiver: None } => Some(Value::Identifier("self".into())),
            Dispatch::Global { .. } | Dispatch::Parent => None,
        };
        let args = self.call_arguments(expr, target, arguments, defaults, last_effect)?;
        let dest = self.temp(&expr.ty, expr.span)?;
        let name = target.name.clone();
        let op = match &target.dispatch {
            Dispatch::ArrayFind { reverse, .. } => {
                let [value, start] = args.as_slice() else {
                    self.issue(
                        "lowering.array-call",
                        "array search requires a value and a start index",
                        expr.span,
                    );
                    return None;
                };
                Op::ArrayFind {
                    reverse: *reverse,
                    dest: dest.clone(),
                    array: receiver?,
                    value: value.clone(),
                    start: start.clone(),
                }
            },
            Dispatch::Global { script } => Op::CallStatic {
                script: script.clone(),
                name,
                dest: dest.clone(),
                args,
            },
            Dispatch::Parent => Op::CallParent {
                name,
                dest: dest.clone(),
                args,
            },
            Dispatch::Method { .. } => Op::CallMethod {
                name,
                receiver: receiver?,
                dest: dest.clone(),
                args,
            },
        };
        self.emit(op, expr.span);
        Some(dest)
    }
}
