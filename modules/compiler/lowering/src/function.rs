//! Shared function lowering state, lifecycle, and MIR allocation.
use folio_hir::{BinaryOperator, ExprId};

use super::{
    BTreeSet, BinaryOp, Decision, Diagnostic, ExpressionFact, ExpressionKind, FlagScope, Function,
    HashMap, Instruction, Local, MemberFact, MemberKind, Op, Outcome, SourceSpan, Statement,
    Symbol, TargetProfile, Type, UnaryOp, UserFlag, Value, flag_bits, literal, member_name, reject,
    type_name,
};

/// Shared declaration layout. Allocate storage reservations once per script.
pub(super) struct Layout<'a> {
    fields: BTreeSet<String>,
    constants: HashMap<&'a Symbol, &'a MemberFact>,
}

impl<'a> Layout<'a> {
    pub(super) fn new(script: &'a folio_hir::Script) -> Self {
        let fields = script
            .members
            .iter()
            .chain(&script.external_members)
            .filter(|member| matches!(member.kind, MemberKind::Variable))
            .filter_map(|member| member_name(&member.symbol))
            .map(str::to_lowercase)
            .collect();
        let constants = script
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
        Self { fields, constants }
    }
}

/// Owns one function's MIR, diagnostics, and allocation counters across lowering phases.
pub(super) struct FunctionLowerer<'a> {
    layout: &'a Layout<'a>,
    member: &'a MemberFact,
    body: &'a folio_hir::Body,
    target: TargetProfile,
    function: Function,
    slots: HashMap<Symbol, String>,
    used_names: BTreeSet<String>,
    generated_temps: BTreeSet<String>,
    next_temp: u32,
    next_label: u32,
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
            _ => (false, false, false),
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
            instructions: Vec::new(),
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
                name: slot.clone(),
                ty: required_type(&parameter.ty, parameter.span)?,
            });
            slots.insert(
                Symbol::Parameter {
                    owner: Box::new(member.symbol.clone()),
                    name: parameter_name,
                },
                slot,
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
            generated_temps: BTreeSet::new(),
            next_temp: 0,
            next_label: 0,
            errors: Vec::new(),
            decisions: Vec::new(),
            user_flags,
        })
    }

    fn issue(&mut self, code: &str, message: impl Into<String>, span: SourceSpan) {
        self.errors.push(reject(code, message, span));
    }

    fn emit(&mut self, op: Op, source: SourceSpan) {
        self.function.instructions.push(Instruction { op, source });
    }

    fn temp(&mut self, ty: &Type, span: SourceSpan) -> Option<Value> {
        let name = loop {
            let name = format!("::folio_temp{}", self.next_temp);
            self.next_temp += 1;
            if self.used_names.insert(name.to_lowercase()) {
                break name;
            }
        };
        self.function.locals.push(Local {
            name: name.clone(),
            ty: required_type(ty, span)
                .map_err(|error| self.errors.push(error))
                .ok()?,
        });
        self.generated_temps.insert(name.clone());
        Some(Value::Identifier(name))
    }

    fn capture(&mut self, value: Value, ty: &Type, span: SourceSpan) -> Option<Value> {
        // Generated slots belong to completed expressions and are never written again.
        if !matches!(&value, Value::Identifier(name) if !name.eq_ignore_ascii_case("self") && !self.generated_temps.contains(name))
        {
            return Some(value);
        }
        let dest = self.temp(ty, span)?;
        self.emit(Op::Assign(dest.clone(), value), span);
        Some(dest)
    }

    fn label(&mut self) -> u32 {
        let value = self.next_label;
        self.next_label += 1;
        value
    }

    pub(super) fn lower(&mut self) {
        self.function.flags = flag_bits(
            &self.member.flags,
            self.user_flags,
            FlagScope::Function,
            self.member.span,
            &mut self.errors,
        );
        if self.function.is_native && !self.body.entry.is_empty() {
            self.issue(
                "target.native-body",
                "native function cannot contain a body",
                self.member.span,
            );
            return;
        }
        for statement in self.body.statements() {
            self.statement(statement);
        }
        if !self.function.is_native && folio_mir::reaches_end(&self.function.instructions) {
            if self.member.ty == Type::Void {
                self.emit(Op::Return(Value::None), self.member.span);
            } else {
                self.issue(
                    "target.missing-return",
                    "non-void function may complete without a return value",
                    self.member.span,
                );
            }
        }
    }

    pub(super) fn finish(self) -> (Option<Function>, Vec<Diagnostic>, Vec<Decision>) {
        let function = self.errors.is_empty().then_some(self.function);
        (function, self.errors, self.decisions)
    }

    fn slot(&mut self, symbol: &Symbol, ty: &Type, span: SourceSpan) -> Option<String> {
        if let Some(value) = self.slots.get(symbol) {
            return Some(value.clone());
        }
        if let Symbol::Local { name, .. } = symbol {
            let mut slot = name.clone();
            if self.layout.fields.contains(&slot.to_lowercase())
                || !self.used_names.insert(slot.to_lowercase())
            {
                slot = format!("::folio_local{}", self.next_temp);
                self.next_temp += 1;
                self.used_names.insert(slot.to_lowercase());
            }
            self.function.locals.push(Local {
                name: slot.clone(),
                ty: required_type(ty, span)
                    .map_err(|error| self.errors.push(error))
                    .ok()?,
            });
            self.slots.insert(symbol.clone(), slot.clone());
            return Some(slot);
        }
        self.issue(
            "lowering.missing-slot",
            "local or parameter slot is unavailable",
            span,
        );
        None
    }
}

fn required_type(ty: &Type, span: SourceSpan) -> Result<String, Diagnostic> {
    type_name(ty).ok_or_else(|| {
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
