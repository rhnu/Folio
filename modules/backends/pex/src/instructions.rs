//! Opcode and control-flow encoding for validated MIR functions.
use folio_mir::{BlockId, Instruction, Terminator};

use super::{
    Diagnostic, Emitter, Function, Op, PexInstruction, PexOpcode, PexValue, SlotId, SourceSpan,
    UnaryOp, Value, binary_opcode, error,
};

/// Record offsets against emitted instruction positions. Multiple empty fallthrough
/// blocks can share a position, and a single branch can require two instructions.
struct Jump {
    pc: usize,
    target: BlockId,
    source: SourceSpan,
}

struct Code<'a> {
    starts: Vec<usize>,
    jumps: Vec<Jump>,
    instructions: Vec<PexInstruction>,
    lines: Option<&'a mut Vec<u16>>,
}

impl Code<'_> {
    fn push(
        &mut self,
        emitter: &mut Emitter<'_>,
        instruction: PexInstruction,
        source: SourceSpan,
    ) -> Result<(), Diagnostic> {
        if self.instructions.len() == usize::from(u16::MAX) {
            return Err(error(
                source,
                "pex.resource",
                "instruction table exceeds 16-bit PEX range",
            ));
        }
        if let Some(lines) = self.lines.as_mut() {
            lines.push(emitter.line(source)?);
        }
        self.instructions.push(instruction);
        Ok(())
    }

    fn jump(
        &mut self,
        emitter: &mut Emitter<'_>,
        target: BlockId,
        condition: Option<(PexValue, bool)>,
        source: SourceSpan,
    ) -> Result<(), Diagnostic> {
        self.jumps.push(Jump {
            pc: self.instructions.len(),
            target,
            source,
        });
        // The last operand is resolved once every block start is known.
        let relative = PexValue::Integer(0);
        let (opcode, args) = match condition {
            Some((value, true)) => (PexOpcode::JmpT, vec![value, relative]),
            Some((value, false)) => (PexOpcode::JmpF, vec![value, relative]),
            None => (PexOpcode::Jmp, vec![relative]),
        };
        self.push(
            emitter,
            Emitter::instruction(opcode, args, Vec::new(), source)?,
            source,
        )
    }

    fn finish(mut self) -> Result<Vec<PexInstruction>, Diagnostic> {
        for Jump { pc, target, source } in self.jumps {
            let offset = branch_offset(&self.starts, pc, target, source)?;
            let operand = self.instructions[pc]
                .arguments
                .last_mut()
                .expect("jump has an offset operand");
            *operand = PexValue::Integer(offset);
        }
        Ok(self.instructions)
    }
}

fn branch_offset(
    starts: &[usize],
    current: usize,
    target: BlockId,
    source: SourceSpan,
) -> Result<i32, Diagnostic> {
    let destination = starts
        .get(target.0)
        .ok_or_else(|| error(source, "pex.branch", "unknown branch target"))?;
    let delta = i128::try_from(*destination).expect("usize fits in i128")
        - i128::try_from(current).expect("usize fits in i128");
    i32::try_from(delta).map_err(|_range_error| {
        error(
            source,
            "pex.branch",
            "branch offset exceeds 32-bit PEX range",
        )
    })
}

impl Emitter<'_> {
    pub(super) fn instructions(
        &mut self,
        function: &Function,
        lines: Option<&mut Vec<u16>>,
    ) -> Result<Vec<PexInstruction>, Diagnostic> {
        let mut code = Code {
            starts: Vec::with_capacity(function.blocks.len()),
            jumps: Vec::new(),
            instructions: Vec::new(),
            lines,
        };
        for (index, block) in function.blocks.iter().enumerate() {
            code.starts.push(code.instructions.len());
            for item in &block.instructions {
                let instruction = self.operation(function, item)?;
                code.push(self, instruction, item.source)?;
            }
            let source = block.source;
            let next = (index + 1 < function.blocks.len()).then_some(BlockId(index + 1));
            match &block.terminator {
                Terminator::Return(value) => {
                    let value = self.value(Some(function), value, source)?;
                    let instruction =
                        Self::instruction(PexOpcode::Return, vec![value], Vec::new(), source)?;
                    code.push(self, instruction, source)?;
                },
                Terminator::Goto(target) => {
                    if Some(*target) != next {
                        code.jump(self, *target, None, source)?;
                    }
                },
                Terminator::Branch {
                    condition,
                    when_true,
                    when_false,
                } => {
                    let condition = self.value(Some(function), condition, source)?;
                    if Some(*when_true) == next {
                        code.jump(self, *when_false, Some((condition, false)), source)?;
                    } else {
                        code.jump(self, *when_true, Some((condition, true)), source)?;
                        if Some(*when_false) != next {
                            code.jump(self, *when_false, None, source)?;
                        }
                    }
                },
            }
        }
        code.finish()
    }

    /// Destinations name typed slots. Input values can also be constants.
    fn operation(
        &mut self,
        function: &Function,
        item: &Instruction,
    ) -> Result<PexInstruction, Diagnostic> {
        let source = item.source;
        let value = |this: &mut Self, v: &Value| this.value(Some(function), v, source);
        let slot = |this: &mut Self, id: &SlotId| this.slot(function, *id, source);
        let (opcode, args) = match &item.op {
            Op::Assign(dest, input) => (
                PexOpcode::Assign,
                vec![slot(self, dest)?, value(self, input)?],
            ),
            Op::Cast(dest, input) => (
                PexOpcode::Cast,
                vec![slot(self, dest)?, value(self, input)?],
            ),
            Op::Unary {
                operator,
                dest,
                value: input,
            } => {
                let opcode = match operator {
                    UnaryOp::Not => PexOpcode::Not,
                    UnaryOp::NegInt => PexOpcode::INeg,
                    UnaryOp::NegFloat => PexOpcode::FNeg,
                };
                (opcode, vec![slot(self, dest)?, value(self, input)?])
            },
            Op::Binary {
                operator,
                dest,
                left,
                right,
            } => (
                binary_opcode(*operator),
                vec![slot(self, dest)?, value(self, left)?, value(self, right)?],
            ),
            Op::CallMethod { .. }
            | Op::CallParent { .. }
            | Op::CallStatic { .. }
            | Op::PropertyGet { .. }
            | Op::PropertySet { .. } => return self.member_operation(function, item),
            Op::ArrayCreate { dest, length } => (
                PexOpcode::ArrayCreate,
                vec![slot(self, dest)?, value(self, length)?],
            ),
            Op::ArrayLength { dest, array } => (
                PexOpcode::ArrayLength,
                vec![slot(self, dest)?, value(self, array)?],
            ),
            Op::ArrayGet { dest, array, index } => (
                PexOpcode::ArrayGetElement,
                vec![slot(self, dest)?, value(self, array)?, value(self, index)?],
            ),
            Op::ArraySet {
                array,
                index,
                value: input,
            } => (
                PexOpcode::ArraySetElement,
                vec![
                    value(self, array)?,
                    value(self, index)?,
                    value(self, input)?,
                ],
            ),
            Op::ArrayFind {
                reverse,
                dest,
                array,
                value: input,
                start,
            } => (
                if *reverse {
                    PexOpcode::ArrayRFindElement
                } else {
                    PexOpcode::ArrayFindElement
                },
                vec![
                    value(self, array)?,
                    slot(self, dest)?,
                    value(self, input)?,
                    value(self, start)?,
                ],
            ),
        };
        Self::instruction(opcode, args, Vec::new(), source)
    }

    /// Method, property and owner operands are identifiers, not string literals.
    fn member_operation(
        &mut self,
        function: &Function,
        item: &Instruction,
    ) -> Result<PexInstruction, Diagnostic> {
        let source = item.source;
        let value = |this: &mut Self, v: &Value| this.value(Some(function), v, source);
        let slot = |this: &mut Self, id: &SlotId| this.slot(function, *id, source);
        let identifier =
            |this: &mut Self, name: &str| this.intern(name, source).map(PexValue::Identifier);
        let mut extra = &[][..];
        let (opcode, args) = match &item.op {
            Op::CallMethod {
                name,
                receiver,
                dest,
                args,
            } => {
                extra = args;
                (
                    PexOpcode::CallMethod,
                    vec![
                        identifier(self, name)?,
                        value(self, receiver)?,
                        slot(self, dest)?,
                    ],
                )
            },
            Op::CallParent { name, dest, args } => {
                extra = args;
                (
                    PexOpcode::CallParent,
                    vec![identifier(self, name)?, slot(self, dest)?],
                )
            },
            Op::CallStatic {
                script,
                name,
                dest,
                args,
            } => {
                extra = args;
                (
                    PexOpcode::CallStatic,
                    vec![
                        identifier(self, script)?,
                        identifier(self, name)?,
                        slot(self, dest)?,
                    ],
                )
            },
            Op::PropertyGet {
                name,
                receiver,
                dest,
            } => (
                PexOpcode::PropGet,
                vec![
                    identifier(self, name)?,
                    value(self, receiver)?,
                    slot(self, dest)?,
                ],
            ),
            Op::PropertySet {
                name,
                receiver,
                value: input,
            } => (
                PexOpcode::PropSet,
                vec![
                    identifier(self, name)?,
                    value(self, receiver)?,
                    value(self, input)?,
                ],
            ),
            _ => unreachable!("member operation selected by opcode dispatch"),
        };
        let variadic = extra
            .iter()
            .map(|arg| value(self, arg))
            .collect::<Result<_, _>>()?;
        Self::instruction(opcode, args, variadic, source)
    }
}

#[cfg(test)]
mod tests;
