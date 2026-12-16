//! Target-legalized, source-mapped operations with typed storage and explicit control flow.

use folio_profiles::{Selection, TargetAbi, TargetProfile};
use folio_source::SourceSpan;

/// ABI type selected by target lowering. A semantic error cannot be represented.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Type {
    None,
    Bool,
    Int,
    Float,
    String,
    Object(String),
    Array(Box<Self>),
}

impl Type {
    pub fn same_type(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Object(left), Self::Object(right)) => left.eq_ignore_ascii_case(right),
            (Self::Array(left), Self::Array(right)) => left.same_type(right),
            _ => self == other,
        }
    }

    pub fn spelling(&self) -> std::borrow::Cow<'_, str> {
        match self {
            Self::None => "None".into(),
            Self::Bool => "Bool".into(),
            Self::Int => "Int".into(),
            Self::Float => "Float".into(),
            Self::String => "String".into(),
            Self::Object(name) => name.as_str().into(),
            Self::Array(item) => format!("{}[]", item.spelling()).into(),
        }
    }
}

/// Storage identity stays independent of the final PEX spelling. Each index
/// belongs to exactly one of the script's or the current function's tables.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SlotId {
    SelfRef,
    State,
    Parameter(usize),
    Local(usize),
    Field(usize),
    Inherited(usize),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    None,
    Bool(bool),
    Int(i32),
    Float(f32),
    String(String),
    Slot(SlotId),
}

/// Operations have already passed target capability selection.
#[derive(Clone, Debug, PartialEq)]
pub enum Op {
    Assign(SlotId, Value),
    Cast(SlotId, Value),
    Unary {
        operator: UnaryOp,
        dest: SlotId,
        value: Value,
    },
    Binary {
        operator: BinaryOp,
        dest: SlotId,
        left: Value,
        right: Value,
    },
    CallMethod {
        name: String,
        receiver: Value,
        dest: SlotId,
        args: Vec<Value>,
    },
    CallParent {
        name: String,
        dest: SlotId,
        args: Vec<Value>,
    },
    CallStatic {
        script: String,
        name: String,
        dest: SlotId,
        args: Vec<Value>,
    },
    PropertyGet {
        name: String,
        receiver: Value,
        dest: SlotId,
    },
    PropertySet {
        name: String,
        receiver: Value,
        value: Value,
    },
    ArrayCreate {
        dest: SlotId,
        length: Value,
    },
    ArrayLength {
        dest: SlotId,
        array: Value,
    },
    ArrayGet {
        dest: SlotId,
        array: Value,
        index: Value,
    },
    ArraySet {
        array: Value,
        index: Value,
        value: Value,
    },
    ArrayFind {
        reverse: bool,
        dest: SlotId,
        array: Value,
        value: Value,
        start: Value,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnaryOp {
    NegInt,
    NegFloat,
    Not,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BinaryOp {
    AddInt,
    AddFloat,
    AddString,
    SubInt,
    SubFloat,
    MulInt,
    MulFloat,
    DivInt,
    DivFloat,
    ModInt,
    Eq,
    Lt,
    Lte,
    Gt,
    Gte,
}

/// Every emitted operation retains the source use that required it.
#[derive(Clone, Debug, PartialEq)]
pub struct Instruction {
    pub op: Op,
    pub source: SourceSpan,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Variable {
    pub name: String,
    pub ty: Type,
    pub initial: Value,
    pub flags: u32,
    pub source: SourceSpan,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Property {
    pub name: String,
    pub ty: Type,
    pub auto_var: Option<SlotId>,
    pub read_only: bool,
    pub getter: Option<Function>,
    pub setter: Option<Function>,
    pub flags: u32,
    pub source: SourceSpan,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Local {
    pub name: String,
    pub ty: Type,
}

/// Parent-owned storage retained for provenance, never emitted locally.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExternalSlot {
    pub owner: String,
    pub name: String,
    pub ty: Type,
}

/// Index into a function's block table. The entry block is always zero.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct BlockId(pub usize);

/// All control transfers are explicit, including void returns and loop back edges.
#[derive(Clone, Debug, PartialEq)]
pub enum Terminator {
    Return(Value),
    Goto(BlockId),
    Branch {
        condition: Value,
        when_true: BlockId,
        when_false: BlockId,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct BasicBlock {
    pub instructions: Vec<Instruction>,
    pub terminator: Terminator,
    /// Span of the terminating statement or condition, including generated transfers.
    pub source: SourceSpan,
}

/// Synthetic runtime methods retain a script origin but have no user debug lines.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FunctionOrigin {
    Source,
    Generated { documentation: &'static str },
}

impl FunctionOrigin {
    pub fn documentation(self) -> &'static str {
        match self {
            Self::Source => "",
            Self::Generated { documentation } => documentation,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Function {
    pub name: String,
    pub state: String,
    pub return_type: Type,
    pub parameters: Vec<Local>,
    pub locals: Vec<Local>,
    pub blocks: Vec<BasicBlock>,
    pub origin: FunctionOrigin,
    pub flags: u32,
    pub is_global: bool,
    pub is_native: bool,
    pub is_event: bool,
    pub source: SourceSpan,
}

/// A single selected source script after target legalization.
#[derive(Clone, Debug, PartialEq)]
pub struct Script {
    pub target: TargetProfile,
    /// Complete metadata table, including the dialect's built-in flags.
    pub flag_table: Vec<(String, u8)>,
    pub name: String,
    pub parent: String,
    pub flags: u32,
    pub auto_state: String,
    pub variables: Vec<Variable>,
    /// Parent-owned fields in nearest-ancestor-first order. Only the first visible name can be addressed.
    pub external_slots: Vec<ExternalSlot>,
    pub properties: Vec<Property>,
    pub functions: Vec<Function>,
    pub state_names: Vec<String>,
    pub source: SourceSpan,
    pub decisions: Vec<Decision>,
}

/// A checked lookup for MIR validation and final identifier allocation.
impl Script {
    pub fn slot<'a>(
        &'a self,
        function: &'a Function,
        id: SlotId,
    ) -> Option<(&'a str, std::borrow::Cow<'a, Type>)> {
        use std::borrow::Cow;
        Some(match id {
            SlotId::SelfRef => ("self", Cow::Owned(Type::Object(self.name.clone()))),
            SlotId::State => ("::State", Cow::Borrowed(&Type::String)),
            SlotId::Field(index) => {
                let slot = self.variables.get(index)?;
                (slot.name.as_str(), Cow::Borrowed(&slot.ty))
            },
            SlotId::Inherited(index) => {
                let slot = self.external_slots.get(index)?;
                (slot.name.as_str(), Cow::Borrowed(&slot.ty))
            },
            SlotId::Parameter(index) | SlotId::Local(index) => {
                let slots = if matches!(id, SlotId::Parameter(_)) {
                    &function.parameters
                } else {
                    &function.locals
                };
                let slot = slots.get(index)?;
                (slot.name.as_str(), Cow::Borrowed(&slot.ty))
            },
        })
    }
}

/// Per-use target selection for explainable build plans.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Decision {
    pub selection: Selection,
    pub source: SourceSpan,
}

/// Runtime declarations shared by lowering and the MIR verifier.
pub fn state_methods(abi: TargetAbi, source: SourceSpan) -> [Function; 2] {
    match abi {
        TargetAbi::SkyrimSe => skyrim::state_methods(source),
    }
}

pub fn is_state_method(abi: TargetAbi, name: &str) -> bool {
    match abi {
        TargetAbi::SkyrimSe => skyrim::STATE_METHODS
            .iter()
            .any(|item| item.eq_ignore_ascii_case(name)),
    }
}

mod skyrim;
mod validation;
pub use validation::{Capacity, ValidationError, ValidationErrorKind, validate};
