//! Validate storage, ABI and every control-flow edge before PEX encoding.
use std::collections::{BTreeMap, BTreeSet};

use crate::{BlockId, Function, Property, Script, SlotId, SourceSpan, Type, Value};

mod declarations;
mod function;

/// The runtime counter that would overflow when linking or packing a script.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Capacity {
    States,
    Variables,
    Properties,
    GlobalFunctions,
    EmptyStateMembers,
    NamedStateMembers(String),
    FrameSlots,
    CallArguments,
}

impl std::fmt::Display for Capacity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::States => f.write_str("local states including the empty state"),
            Self::Variables => f.write_str("local fields including Auto property storage"),
            Self::Properties => f.write_str("local properties"),
            Self::GlobalFunctions => f.write_str("global functions"),
            Self::EmptyStateMembers => {
                f.write_str("empty-state instance functions including GetState and GotoState")
            },
            Self::NamedStateMembers(name) => write!(f, "instance functions in state {name}"),
            Self::FrameSlots => f.write_str("parameters and locals including temporaries"),
            Self::CallArguments => f.write_str("call arguments after filling defaults"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ValidationError {
    pub source: SourceSpan,
    pub kind: ValidationErrorKind,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ValidationErrorKind {
    InvalidName(String),
    DuplicateName(String),
    UnknownSlot(SlotId),
    ShadowedSlot {
        slot: SlotId,
        name: String,
    },
    InvalidDestination,
    InstanceInGlobal,
    MissingParent,
    InvalidStateAccess,
    InvalidStateMethod(String),
    MissingBlock(BlockId),
    NativeBody,
    InvalidEvent,
    InvalidProperty,
    InvalidFlags,
    InvalidState(String),
    GlobalInState(String),
    InvalidType {
        role: &'static str,
        actual: Type,
    },
    TypeMismatch {
        role: &'static str,
        expected: Type,
        actual: Type,
    },
    InvalidArrayLength {
        limit: u32,
    },
    InvalidCall(String),
    Capacity {
        resource: Capacity,
        actual: usize,
        limit: usize,
    },
    NonConstantInitializer,
    NonFiniteFloat,
}

impl std::fmt::Display for ValidationErrorKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidName(name) => write!(f, "invalid MIR name {name:?}"),
            Self::DuplicateName(name) => write!(f, "duplicate MIR name {name}"),
            Self::UnknownSlot(slot) => write!(f, "unknown MIR storage slot {slot:?}"),
            Self::ShadowedSlot { slot, name } => {
                write!(
                    f,
                    "PEX name {name} addresses different storage than {slot:?}"
                )
            },
            Self::InvalidDestination => write!(f, "MIR destination is not writable storage"),
            Self::InstanceInGlobal => write!(f, "global MIR function accesses instance storage"),
            Self::MissingParent => write!(f, "inherited storage or parent call requires a parent"),
            Self::InvalidStateAccess => write!(f, "only compiler state methods may access ::State"),
            Self::InvalidStateMethod(name) => {
                write!(f, "missing or invalid compiler state method {name}")
            },
            Self::MissingBlock(block) => write!(f, "MIR block {} is missing", block.0),
            Self::NativeBody => write!(f, "native MIR function contains executable operations"),
            Self::InvalidEvent => write!(f, "MIR event must be an instance method returning None"),
            Self::InvalidFlags => write!(f, "invalid flag table, scope or unallocated flag bit"),
            Self::InvalidProperty => write!(
                f,
                "invalid MIR property access, signature or backing storage"
            ),
            Self::InvalidState(state) => write!(f, "undefined MIR state {state}"),
            Self::GlobalInState(state) => write!(f, "global function in named state {state}"),
            Self::InvalidType { role, actual } => {
                write!(f, "invalid {role} type {}", actual.spelling())
            },
            Self::TypeMismatch {
                role,
                expected,
                actual,
            } => {
                write!(
                    f,
                    "{role} expects {}, got {}",
                    expected.spelling(),
                    actual.spelling()
                )
            },
            Self::InvalidArrayLength { limit } => {
                write!(f, "array length must be an integer literal in 1..={limit}")
            },
            Self::InvalidCall(name) => write!(f, "invalid dispatch or argument count for {name}"),
            Self::Capacity {
                resource,
                actual,
                limit,
            } => {
                write!(f, "{actual} {resource} exceed the target limit of {limit}")
            },
            Self::NonConstantInitializer => write!(f, "MIR field initializer is not constant"),
            Self::NonFiniteFloat => write!(f, "a MIR float literal must be finite"),
        }
    }
}

fn error(errors: &mut Vec<ValidationError>, source: SourceSpan, kind: ValidationErrorKind) {
    errors.push(ValidationError { source, kind });
}

fn check_capacity(
    errors: &mut Vec<ValidationError>,
    source: SourceSpan,
    resource: Capacity,
    actual: usize,
    limit: usize,
) {
    if actual > limit {
        error(
            errors,
            source,
            ValidationErrorKind::Capacity {
                resource,
                actual,
                limit,
            },
        );
    }
}

/// MIR names follow Papyrus's case-insensitive identity, independent of spelling.
fn unique(
    names: &mut BTreeSet<String>,
    name: &str,
    source: SourceSpan,
    errors: &mut Vec<ValidationError>,
) {
    if !names.insert(name.to_ascii_lowercase()) {
        error(
            errors,
            source,
            ValidationErrorKind::DuplicateName(name.into()),
        );
    }
}

/// References to installed SDK types carry no ancestry graph in MIR. HIR has
/// already proved nominal conversions. Arrays are invariant even for objects.
fn assignable(actual: &Type, expected: &Type) -> bool {
    actual.same_type(expected)
        || matches!(
            (actual, expected),
            (Type::Object(_), Type::Object(_)) | (Type::None, Type::Object(_) | Type::Array(_))
        )
}

fn expect_type(
    errors: &mut Vec<ValidationError>,
    source: SourceSpan,
    role: &'static str,
    actual: &Type,
    expected: &Type,
) {
    if !assignable(actual, expected) {
        error(
            errors,
            source,
            ValidationErrorKind::TypeMismatch {
                role,
                expected: expected.clone(),
                actual: actual.clone(),
            },
        );
    }
}

/// Slot operands must be resolved against their owning function.
fn literal_type(
    value: &Value,
    source: SourceSpan,
    errors: &mut Vec<ValidationError>,
) -> Option<&'static Type> {
    Some(match value {
        Value::None => &Type::None,
        Value::Bool(_) => &Type::Bool,
        Value::Int(_) => &Type::Int,
        Value::Float(value) => {
            if !value.is_finite() {
                error(errors, source, ValidationErrorKind::NonFiniteFloat);
            }
            &Type::Float
        },
        Value::String(_) => &Type::String,
        Value::Slot(_) => return None,
    })
}

/// The PEX frame resolves storage by spelling. Build the visible script names
/// once, keeping separate signatures for instance and static dispatch.
#[derive(Default)]
struct Layout<'a> {
    fields: BTreeMap<String, SlotId>,
    methods: BTreeMap<String, &'a Function>,
    globals: BTreeMap<String, &'a Function>,
    properties: BTreeMap<String, &'a Property>,
}

/// Validate all functions, including property accessors and unreachable blocks.
/// Definite assignment is not required because Papyrus storage has typed defaults.
///
/// # Errors
/// Returns every invalid storage, property, state, or control-flow fact.
pub fn validate(script: &Script) -> Result<(), Vec<ValidationError>> {
    let mut errors = Vec::new();
    let layout = declarations::validate(script, &mut errors);
    let accessors = script
        .properties
        .iter()
        .flat_map(|property| property.getter.iter().chain(&property.setter));
    for function in script.functions.iter().chain(accessors) {
        function::validate(script, &layout, function, &mut errors);
    }
    tracing::debug!(phase = "mir.validate", script = %script.name,
        target = script.target.id(), functions = script.functions.len(),
        errors = errors.len(), "validated MIR storage and control flow");
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors)
    }
}

#[cfg(test)]
mod tests;
