//! Skyrim PEX emission from validated, target-legal MIR.

use std::{
    collections::{BTreeMap, HashMap},
    sync::Arc,
};

use folio_diagnostics::{Diagnostic, Severity};
use folio_format_pex::{
    PexDebugFunctionInfo, PexDebugFunctionType, PexDebugInfo, PexFile, PexFunction, PexHeader,
    PexInstruction, PexLocal, PexObject, PexOpcode, PexParameter, PexProperty, PexState,
    PexStringId, PexUserFlag, PexValue, PexVariable, PexVersion, SKYRIM_WRITE_VERSION,
};
use folio_mir::{BinaryOp, Function, FunctionOrigin, Op, Script, SlotId, UnaryOp, Value};
use folio_source::{FileId, LineIndex, SourceSpan};

mod instructions;

/// Explicit metadata supplied by project build planning for reproducible PEX.
#[derive(Clone, Debug, Default)]
pub struct EmissionOptions {
    pub source_file_name: String,
    pub user_name: String,
    pub computer_name: String,
    pub compilation_time: u64,
    pub debug_info: bool,
    pub source_text: BTreeMap<FileId, Arc<str>>,
}

/// Encode one script after target legalization and MIR validation.
///
/// # Errors
/// Returns diagnostics for unsupported targets, invalid MIR, or PEX layout limits.
pub fn emit(script: &Script, options: &EmissionOptions) -> Result<Vec<u8>, Vec<Diagnostic>> {
    let span = tracing::debug_span!("emit_pex", script = %script.name, target = script.target.id);
    let _entered = span.enter();
    let target = script.target;
    if target.id != folio_profiles::TargetProfile::skyrim_se().id
        || PexVersion::new(target.pex_major, target.pex_minor) != SKYRIM_WRITE_VERSION
    {
        return Err(vec![error(
            script.source,
            "pex.target",
            format!(
                "cannot emit PEX {}.{} for {}",
                target.pex_major, target.pex_minor, target.id
            ),
        )]);
    }
    if let Err(errors) = folio_mir::validate(script) {
        return Err(errors
            .into_iter()
            .map(|entry| error(entry.source, "pex.mir", entry.kind.to_string()))
            .collect());
    }
    let mut emitter = Emitter::new(script, options);
    let object = match emitter.object() {
        Ok(object) => object,
        Err(err) => return Err(vec![err]),
    };
    emitter.file.objects.push(object);
    if options.debug_info {
        emitter.file.debug_info = Some(PexDebugInfo {
            modification_time: options.compilation_time,
            functions: emitter.debug_functions,
        });
    }
    emitter
        .file
        .write_to_vec()
        .map_err(|err| vec![error(script.source, "pex.encode", err.to_string())])
}

fn error(source: SourceSpan, code: &str, message: impl Into<String>) -> Diagnostic {
    Diagnostic::new(code, Severity::Error, message).at(source)
}

struct Emitter<'a> {
    script: &'a Script,
    options: &'a EmissionOptions,
    file: PexFile,
    debug_functions: Vec<PexDebugFunctionInfo>,
    line_indices: BTreeMap<FileId, LineIndex>,
}

impl<'a> Emitter<'a> {
    fn new(script: &'a Script, options: &'a EmissionOptions) -> Self {
        let file = PexFile::new(PexHeader::skyrim(
            options.compilation_time,
            &options.source_file_name,
            &options.user_name,
            &options.computer_name,
        ));
        Self {
            script,
            options,
            file,
            debug_functions: Vec::new(),
            line_indices: BTreeMap::new(),
        }
    }

    fn intern(&mut self, text: &str, source: SourceSpan) -> Result<PexStringId, Diagnostic> {
        self.file
            .intern(text)
            .map_err(|err| error(source, "pex.resource", err.to_string()))
    }

    fn slot(
        &mut self,
        function: &Function,
        id: SlotId,
        source: SourceSpan,
    ) -> Result<PexValue, Diagnostic> {
        let (name, _) = self.script.slot(function, id).ok_or_else(|| {
            error(
                source,
                "pex.slot",
                format!("unknown MIR storage slot {id:?}"),
            )
        })?;
        Ok(PexValue::Identifier(self.intern(name, source)?))
    }

    fn value(
        &mut self,
        function: Option<&Function>,
        value: &Value,
        source: SourceSpan,
    ) -> Result<PexValue, Diagnostic> {
        Ok(match value {
            Value::None => PexValue::None,
            Value::Bool(v) => PexValue::Bool(*v),
            Value::Int(v) => PexValue::Integer(*v),
            Value::Float(v) => PexValue::Float(*v),
            Value::String(v) => PexValue::String(self.intern(v, source)?),
            Value::Slot(id) => {
                let function = function.ok_or_else(|| {
                    error(
                        source,
                        "pex.slot",
                        "a field initializer cannot read a storage slot",
                    )
                })?;
                self.slot(function, *id, source)?
            },
        })
    }

    fn instruction(
        opcode: PexOpcode,
        args: Vec<PexValue>,
        extra: Vec<PexValue>,
        source: SourceSpan,
    ) -> Result<PexInstruction, Diagnostic> {
        PexInstruction::new_variadic(opcode, args, extra)
            .map_err(|err| error(source, "pex.instruction", err.to_string()))
    }

    fn object(&mut self) -> Result<PexObject, Diagnostic> {
        let source = self.script.source;
        let empty = self.intern("", source)?;
        let name = self.intern(&self.script.name, source)?;
        let parent_class_name = self.intern(&self.script.parent, source)?;
        let auto_state_name = self.intern(&self.script.auto_state, source)?;
        self.user_flags(source)?;

        let mut variables = Vec::with_capacity(self.script.variables.len());
        for var in &self.script.variables {
            variables.push(PexVariable {
                name: self.intern(&var.name, var.source)?,
                type_name: self.intern(&var.ty.spelling(), var.source)?,
                user_flags: var.flags,
                default_value: self.value(None, &var.initial, var.source)?,
            });
        }
        let states = self.states(name, empty)?;
        let properties = self.properties(name, empty, &variables)?;
        Ok(PexObject {
            name,
            parent_class_name,
            documentation_string: empty,
            user_flags: self.script.flags,
            auto_state_name,
            variables,
            properties,
            states,
        })
    }

    /// Emit each state, including empty declarations, in the order chosen by lowering.
    fn states(
        &mut self,
        object: PexStringId,
        empty: PexStringId,
    ) -> Result<Vec<PexState>, Diagnostic> {
        let mut states = Vec::with_capacity(1 + self.script.state_names.len());
        states.push(PexState {
            name: empty,
            functions: Vec::new(),
        });
        let mut indices = HashMap::with_capacity(self.script.state_names.len());
        for name in &self.script.state_names {
            indices.insert(name.to_ascii_lowercase(), states.len());
            states.push(PexState {
                name: self.intern(name, self.script.source)?,
                functions: Vec::new(),
            });
        }
        for function in &self.script.functions {
            let index = if function.state.is_empty() {
                0
            } else {
                *indices
                    .get(&function.state.to_ascii_lowercase())
                    .ok_or_else(|| {
                        error(
                            function.source,
                            "pex.state",
                            format!("undefined state {}", function.state),
                        )
                    })?
            };
            let state = &mut states[index];
            state
                .functions
                .push(self.function(function, object, state.name, None)?);
        }
        Ok(states)
    }

    /// Preserve the exact allocation used to compute all metadata masks.
    fn user_flags(&mut self, source: SourceSpan) -> Result<(), Diagnostic> {
        for (flag, bit_index) in &self.script.flag_table {
            let name = self.intern(flag, source)?;
            self.file.user_flags.push(PexUserFlag {
                name,
                bit_index: *bit_index,
            });
        }
        Ok(())
    }

    /// Emit property storage and accessor metadata using the validated object layout.
    fn properties(
        &mut self,
        name: PexStringId,
        empty: PexStringId,
        variables: &[PexVariable],
    ) -> Result<Vec<PexProperty>, Diagnostic> {
        let mut properties = Vec::with_capacity(self.script.properties.len());
        for prop in &self.script.properties {
            let prop_name = self.intern(&prop.name, prop.source)?;
            let type_name = self.intern(&prop.ty.spelling(), prop.source)?;
            let auto_var = match prop.auto_var {
                Some(SlotId::Field(index)) => {
                    let variable = variables.get(index).ok_or_else(|| {
                        error(
                            prop.source,
                            "pex.property",
                            "auto property backing variable is missing",
                        )
                    })?;
                    Some(variable.name)
                },
                Some(_) => {
                    return Err(error(
                        prop.source,
                        "pex.property",
                        "an auto property must use its own field",
                    ));
                },
                None => None,
            };
            let is_auto = auto_var.is_some();
            let mut accessor = |function: &Option<Function>, kind| {
                function
                    .as_ref()
                    .map(|function| self.function(function, name, empty, Some((prop_name, kind))))
                    .transpose()
            };
            let read_function = accessor(&prop.getter, PexDebugFunctionType::Getter)?;
            let write_function = accessor(&prop.setter, PexDebugFunctionType::Setter)?;
            properties.push(PexProperty {
                name: prop_name,
                type_name,
                documentation_string: empty,
                user_flags: prop.flags,
                is_readable: is_auto || read_function.is_some(),
                is_writable: (is_auto && !prop.read_only) || write_function.is_some(),
                is_auto,
                auto_var,
                read_function,
                write_function,
            });
        }
        Ok(properties)
    }

    fn function(
        &mut self,
        function: &Function,
        object_name: PexStringId,
        state_name: PexStringId,
        accessor: Option<(PexStringId, PexDebugFunctionType)>,
    ) -> Result<PexFunction, Diagnostic> {
        let source = function.source;
        let name = self.intern(&function.name, source)?;
        let return_type_name = self.intern(&function.return_type.spelling(), source)?;
        let documentation_string = self.intern(function.origin.documentation(), source)?;
        let mut parameters = Vec::with_capacity(function.parameters.len());
        for parameter in &function.parameters {
            parameters.push(PexParameter {
                name: self.intern(&parameter.name, source)?,
                type_name: self.intern(&parameter.ty.spelling(), source)?,
            });
        }
        let mut locals = Vec::with_capacity(function.locals.len());
        for local in &function.locals {
            locals.push(PexLocal {
                name: self.intern(&local.name, source)?,
                type_name: self.intern(&local.ty.spelling(), source)?,
            });
        }
        let debug = self.options.debug_info && function.origin == FunctionOrigin::Source;
        let mut lines = debug.then(Vec::new);
        let instructions = self.instructions(function, lines.as_mut())?;
        if let Some(instruction_line_map) = lines {
            let (function_name, function_type) =
                accessor.unwrap_or((name, PexDebugFunctionType::Normal));
            self.debug_functions.push(PexDebugFunctionInfo {
                object_name,
                state_name,
                function_name,
                function_type,
                instruction_line_map,
            });
        }
        Ok(PexFunction {
            name,
            return_type_name,
            documentation_string,
            user_flags: function.flags,
            is_global: function.is_global,
            is_native: function.is_native,
            parameters,
            locals,
            instructions,
        })
    }

    fn line(&mut self, source: SourceSpan) -> Result<u16, Diagnostic> {
        let Some(text) = self.options.source_text.get(&source.file) else {
            return Ok(0);
        };
        let index = self
            .line_indices
            .entry(source.file)
            .or_insert_with(|| LineIndex::from_arc(Arc::clone(text)));
        let Some((line, _)) = index.line_col(source.range.start) else {
            return Err(error(
                source,
                "pex.debug",
                "source span lies outside debug source text",
            ));
        };
        u16::try_from(line + 1).map_err(|_range_error| {
            error(source, "pex.debug", "source line exceeds 16-bit PEX range")
        })
    }
}

#[cfg(test)]
mod tests;

fn binary_opcode(operator: BinaryOp) -> PexOpcode {
    match operator {
        BinaryOp::AddInt => PexOpcode::IAdd,
        BinaryOp::AddFloat => PexOpcode::FAdd,
        BinaryOp::AddString => PexOpcode::StrCat,
        BinaryOp::SubInt => PexOpcode::ISub,
        BinaryOp::SubFloat => PexOpcode::FSub,
        BinaryOp::MulInt => PexOpcode::IMul,
        BinaryOp::MulFloat => PexOpcode::FMul,
        BinaryOp::DivInt => PexOpcode::IDiv,
        BinaryOp::DivFloat => PexOpcode::FDiv,
        BinaryOp::ModInt => PexOpcode::IMod,
        BinaryOp::Eq => PexOpcode::CmpEq,
        BinaryOp::Lt => PexOpcode::CmpLt,
        BinaryOp::Lte => PexOpcode::CmpLte,
        BinaryOp::Gt => PexOpcode::CmpGt,
        BinaryOp::Gte => PexOpcode::CmpGte,
    }
}
