//! Shared function lowering state, lifecycle, and MIR allocation.
use folio_hir::{BinaryOperator, BinaryOperatorToken, ExprId, MemberNamespace};
use folio_mir::{FunctionOrigin, Terminator};

use super::{
    BTreeSet, BinaryOp, Decision, Diagnostic, ExpressionFact, ExpressionKind, Feature, FlagScope,
    Function, HashMap, Local, LoweringError, MemberFact, MemberKind, MirType, Op, SlotId,
    SourceSpan, Statement, Symbol, TargetProfile, Type, UnaryOp, UserFlag, Value, flag_bits,
    literal, member_name, reject, target_type,
};
mod flow;
use flow::Flow;

/// Select the physical slots once in script scope. Owner identity remains intact
/// even when a child and two ancestors declare equally named private fields.
pub(super) struct Layout<'a> {
    fields: BTreeSet<String>,
    storage: HashMap<Symbol, SlotId>,
    constants: HashMap<&'a Symbol, &'a MemberFact>,
    cancelled: &'a dyn Fn() -> bool,
}

impl<'a> Layout<'a> {
    pub(super) fn new(
        source: &'a folio_hir::Script,
        script: &folio_mir::Script,
        cancelled: &'a dyn Fn() -> bool,
    ) -> Self {
        let mut fields = BTreeSet::new();
        let mut storage = HashMap::new();
        for (index, field) in script.variables.iter().enumerate() {
            fields.insert(field.name.to_lowercase());
            storage.insert(
                Symbol::Member {
                    script: script.name.clone(),
                    name: field.name.clone(),
                    namespace: MemberNamespace::Variable,
                },
                SlotId::Field(index),
            );
        }
        for (index, field) in script.external_slots.iter().enumerate() {
            fields.insert(field.name.to_lowercase());
            storage.insert(
                Symbol::Member {
                    script: field.owner.clone(),
                    name: field.name.clone(),
                    namespace: MemberNamespace::Variable,
                },
                SlotId::Inherited(index),
            );
        }
        for property in &script.properties {
            if let Some(slot) = property.auto_var {
                storage.insert(
                    Symbol::Member {
                        script: script.name.clone(),
                        name: property.name.clone(),
                        namespace: MemberNamespace::Property,
                    },
                    slot,
                );
            }
        }
        let constants = source
            .members
            .iter()
            .filter(|member| {
                matches!(
                    member.kind,
                    MemberKind::Property {
                        auto: true,
                        read_only: true
                    }
                )
            })
            .map(|member| (&member.symbol, member))
            .collect();
        Self {
            fields,
            storage,
            constants,
            cancelled,
        }
    }
}

/// Owns one function's MIR, diagnostics, and allocation counters across lowering phases.
pub(super) struct FunctionLowerer<'a> {
    layout: &'a Layout<'a>,
    member: &'a MemberFact,
    body: &'a folio_hir::Body,
    target: TargetProfile,
    function: Function,
    slots: HashMap<Symbol, SlotId>,
    used_names: BTreeSet<String>,
    flow: Flow,
    interrupted: bool,
    errors: Vec<Diagnostic>,
    decisions: Vec<Decision>,
    user_flags: &'a [UserFlag],
}

mod call;
mod expression;
mod statement;

impl<'a> FunctionLowerer<'a> {
    pub(super) fn new(
        layout: &'a Layout<'a>,
        member: &'a MemberFact,
        body: &'a folio_hir::Body,
        target: TargetProfile,
        user_flags: &'a [UserFlag],
    ) -> Result<Self, Diagnostic> {
        let (event, global, native) = match &member.kind {
            MemberKind::Function {
                event,
                global,
                native,
            } => (*event, *global, *native),
            _ => {
                return Err(reject(
                    "lowering.missing-member",
                    "expected a callable signature",
                    member.span,
                ));
            },
        };
        let name = member_name(&member.symbol)
            .ok_or_else(|| {
                reject(
                    "lowering.missing-member",
                    "invalid callable identity",
                    member.span,
                )
            })?
            .to_owned();
        let state = match &member.symbol {
            Symbol::StateMember { state, .. } => state.clone(),
            _ => String::new(),
        };
        let mut function = Function {
            name,
            state,
            return_type: required_type(&member.ty, member.span)?,
            parameters: Vec::new(),
            locals: Vec::new(),
            blocks: Vec::new(),
            origin: FunctionOrigin::Source,
            flags: 0,
            is_global: global,
            is_native: native,
            is_event: event,
            source: member.span,
        };
        let mut slots = HashMap::new();
        // PEX addresses parameters, locals and fields with the same identifier.
        // Preserve field names used by saved objects even when a parameter hides one.
        let mut used_names = BTreeSet::new();
        for (index, parameter) in member.parameters.iter().enumerate() {
            let parameter_name = parameter.name.clone();
            let slot = if !layout.fields.contains(&parameter_name.to_lowercase())
                && used_names.insert(parameter_name.to_lowercase())
            {
                parameter_name.clone()
            } else {
                format!("::folio_arg{index}")
            };
            function.parameters.push(Local {
                name: slot,
                ty: required_type(&parameter.ty, parameter.span)?,
            });
            slots.insert(
                Symbol::Parameter {
                    owner: Box::new(member.symbol.clone()),
                    name: parameter_name,
                },
                SlotId::Parameter(index),
            );
        }
        Ok(Self {
            layout,
            member,
            body,
            target,
            function,
            slots,
            used_names,
            flow: Flow::default(),
            interrupted: false,
            errors: Vec::new(),
            decisions: Vec::new(),
            user_flags,
        })
    }

    fn issue(&mut self, code: &str, message: impl Into<String>, span: SourceSpan) {
        self.errors.push(reject(code, message, span));
    }

    fn select(&mut self, feature: Feature, span: SourceSpan) -> Option<()> {
        let decision = super::select(self.target.abi, feature, span)
            .map_err(|issue| self.errors.push(issue))
            .ok()?;
        self.decisions.push(decision);
        Some(())
    }

    fn binary(&mut self, operator: BinaryOperatorToken, ty: &Type, code: &str) -> Option<BinaryOp> {
        if operator.kind == BinaryOperator::Remainder {
            match ty {
                Type::Int => self.select(Feature::IntegerRemainder, operator.span)?,
                Type::Float => self.select(Feature::FloatRemainder, operator.span)?,
                _ => {},
            }
        }
        binary_op(operator.kind, ty).or_else(|| {
            self.issue(
                code,
                format!("unsupported {:?} operator for {ty:?}", operator.kind),
                operator.span,
            );
            None
        })
    }

    fn emit(&mut self, op: Op, source: SourceSpan) { self.flow.emit(op, source); }

    fn temp(&mut self, ty: &Type, span: SourceSpan) -> Option<SlotId> {
        let ty = required_type(ty, span)
            .map_err(|error| self.errors.push(error))
            .ok()?;
        let index = self.function.locals.len();
        // The source grammar reserves the :: prefix for compiler storage.
        self.function.locals.push(Local {
            name: format!("::folio_temp{index}"),
            ty,
        });
        Some(SlotId::Local(index))
    }

    fn capture(&mut self, value: Value, ty: &Type, span: SourceSpan) -> Option<Value> {
        // Re-entrant calls can mutate object state. Frame slots are private to this call.
        if !matches!(
            value,
            Value::Slot(SlotId::Field(_) | SlotId::Inherited(_) | SlotId::State)
        ) {
            return Some(value);
        }
        let dest = self.temp(ty, span)?;
        self.emit(Op::Assign(dest, value), span);
        Some(Value::Slot(dest))
    }

    pub(super) fn lower(&mut self) -> Result<(), LoweringError> {
        let span = self.member.span;
        self.function.flags = flag_bits(
            &self.member.flags,
            self.user_flags,
            FlagScope::Function,
            span,
            &mut self.errors,
        );
        if self.function.is_native {
            if !self.body.entry.is_empty() {
                self.issue(
                    "target.native-body",
                    "native function cannot contain a body",
                    span,
                );
            }
            return Ok(());
        }
        let entry = self.flow.reserve();
        self.flow.enter(entry);
        self.statements(&self.body.entry);
        if self.interrupted {
            return Err(LoweringError::Cancelled);
        }
        if self.flow.is_open() && self.errors.is_empty() {
            if self.member.ty == Type::Void {
                self.flow.terminate(Terminator::Return(Value::None), span);
            } else {
                self.issue(
                    "target.missing-return",
                    "non-void function may complete without a return value",
                    span,
                );
            }
        }
        if self.errors.is_empty() {
            if let Some(blocks) = std::mem::take(&mut self.flow).finish() {
                self.function.blocks = blocks;
            } else {
                self.issue("lowering.open-block", "unresolved control-flow edge", span);
            }
        }
        Ok(())
    }

    pub(super) fn finish(self) -> (Option<Function>, Vec<Diagnostic>, Vec<Decision>) {
        let function = self.errors.is_empty().then_some(self.function);
        (function, self.errors, self.decisions)
    }

    fn declare_local(&mut self, symbol: &Symbol, ty: &Type, span: SourceSpan) -> Option<SlotId> {
        let Symbol::Local { name, .. } = symbol else {
            self.issue(
                "lowering.invalid-local",
                "expected a local variable declaration",
                span,
            );
            return None;
        };
        let index = self.function.locals.len();
        let slot = SlotId::Local(index);
        let name = if self.layout.fields.contains(&name.to_lowercase())
            || !self.used_names.insert(name.to_lowercase())
        {
            format!("::folio_local{index}")
        } else {
            name.clone()
        };
        self.function.locals.push(Local {
            name,
            ty: required_type(ty, span)
                .map_err(|error| self.errors.push(error))
                .ok()?,
        });
        if self.slots.insert(symbol.clone(), slot).is_some() {
            self.issue(
                "lowering.duplicate-local",
                "local storage was already assigned",
                span,
            );
            return None;
        }
        Some(slot)
    }
}

fn required_type(ty: &Type, span: SourceSpan) -> Result<MirType, Diagnostic> {
    target_type(ty).ok_or_else(|| {
        reject(
            "target.invalid-type",
            "unrepresentable type in function",
            span,
        )
    })
}

fn binary_op(operator: BinaryOperator, ty: &Type) -> Option<BinaryOp> {
    use BinaryOperator::{
        Add, Divide, Equal, Greater, GreaterEqual, Less, LessEqual, Multiply, NotEqual, Remainder,
        Subtract,
    };
    Some(match (operator, ty) {
        (Add, Type::String) => BinaryOp::AddString,
        (Add, Type::Float) => BinaryOp::AddFloat,
        (Add, Type::Int) => BinaryOp::AddInt,
        (Subtract, Type::Float) => BinaryOp::SubFloat,
        (Subtract, Type::Int) => BinaryOp::SubInt,
        (Multiply, Type::Float) => BinaryOp::MulFloat,
        (Multiply, Type::Int) => BinaryOp::MulInt,
        (Divide, Type::Float) => BinaryOp::DivFloat,
        (Divide, Type::Int) => BinaryOp::DivInt,
        (Remainder, Type::Int) => BinaryOp::ModInt,
        (Equal | NotEqual, _) => BinaryOp::Eq,
        (Less, _) => BinaryOp::Lt,
        (LessEqual, _) => BinaryOp::Lte,
        (Greater, _) => BinaryOp::Gt,
        (GreaterEqual, _) => BinaryOp::Gte,
        _ => return None,
    })
}
