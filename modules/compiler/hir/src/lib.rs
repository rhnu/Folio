//! Owned, source mapped semantic input and typed facts shared by analysis clients.

pub use folio_papyrus::{
    MemberNamespace, decode_integer_literal, decode_string_literal, normalize_constant_literal_text,
};
use folio_source::SourceSpan;

/// A name and its original source range, before name binding.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NameRef {
    pub text: String,
    pub span: SourceSpan,
}

/// Semantic type facts; `Error` prevents one failed lookup from cascading.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Type {
    Void,
    Int,
    Float,
    Bool,
    String,
    Script(String),
    Array(Box<Self>),
    None,
    Error,
}

impl Type {
    /// Validate the declaration shape before constructing a semantic type.
    pub fn from_spelling(text: &str, dialect: folio_papyrus::PapyrusDialect) -> Self {
        let Some((name, array)) = dialect.type_shape(text.trim()) else {
            return Self::Error;
        };
        let element = match name.to_ascii_lowercase().as_str() {
            "int" => Self::Int,
            "float" => Self::Float,
            "bool" => Self::Bool,
            "string" => Self::String,
            _ => Self::Script(name.to_owned()),
        };
        if array {
            Self::Array(Box::new(element))
        } else {
            element
        }
    }

    /// Compares Papyrus type identities while preserving their original spelling.
    pub fn same_type(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Script(left), Self::Script(right)) => left.eq_ignore_ascii_case(right),
            (Self::Array(left), Self::Array(right)) => left.same_type(right),
            _ => self == other,
        }
    }
}

/// Stable semantic identity within one analysis view.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Symbol {
    Script(String),
    /// Restricted ancestor-call context, never an ordinary script value.
    ParentReceiver {
        script: String,
    },
    /// Compiler-provided operations independent of CK or SDK declarations.
    Intrinsic {
        name: String,
    },
    Member {
        namespace: MemberNamespace,
        script: String,
        name: String,
    },
    StateMember {
        script: String,
        state: String,
        name: String,
    },
    PropertyAccessor {
        script: String,
        property: String,
        name: String,
    },
    Parameter {
        owner: Box<Self>,
        name: String,
    },
    Local {
        owner: Box<Self>,
        name: String,
        /// Declaration byte offset distinguishes equally named sibling-block locals.
        identity: usize,
    },
}

/// A case-insensitive semantic key. Local declaration offsets remain part of identity.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct SymbolKey(Symbol);

impl SymbolKey {
    pub fn new(symbol: &Symbol) -> Self {
        fn normalize(symbol: &mut Symbol) {
            match symbol {
                Symbol::Script(name)
                | Symbol::ParentReceiver { script: name }
                | Symbol::Intrinsic { name } => *name = name.to_lowercase(),
                Symbol::Member { script, name, .. } => {
                    *script = script.to_lowercase();
                    *name = name.to_lowercase();
                },
                Symbol::StateMember {
                    script,
                    state,
                    name,
                } => {
                    *script = script.to_lowercase();
                    *state = state.to_lowercase();
                    *name = name.to_lowercase();
                },
                Symbol::PropertyAccessor {
                    script,
                    property,
                    name,
                } => {
                    *script = script.to_lowercase();
                    *property = property.to_lowercase();
                    *name = name.to_lowercase();
                },
                Symbol::Parameter { owner, name } | Symbol::Local { owner, name, .. } => {
                    normalize(owner);
                    *name = name.to_lowercase();
                },
            }
        }
        let mut symbol = symbol.clone();
        normalize(&mut symbol);
        Self(symbol)
    }
}

/// A resolved use, including the original spelling and its defining location.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Binding {
    pub name: NameRef,
    pub symbol: Symbol,
    pub definition: Option<SourceSpan>,
}

mod body;
pub use body::*;

/// Source declaration information required for target layout and ABI lowering.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MemberKind {
    Variable,
    Property {
        auto: bool,
        read_only: bool,
    },
    /// Imported PEX signatures can lack enough information to classify a callable.
    UnknownCallable {
        global: bool,
    },
    Function {
        event: bool,
        global: bool,
        native: bool,
    },
}

impl MemberKind {
    pub const fn namespace(&self) -> MemberNamespace {
        match self {
            Self::Variable => MemberNamespace::Variable,
            Self::Property { .. } => MemberNamespace::Property,
            Self::Function { .. } | Self::UnknownCallable { .. } => MemberNamespace::Callable,
        }
    }
}

/// A missing default and a default lost during PEX extraction have different semantics.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ParameterDefault {
    Required,
    Literal(String),
    Unknown,
}

impl ParameterDefault {
    pub fn literal(&self) -> Option<&str> {
        match self {
            Self::Literal(value) => Some(value),
            Self::Required | Self::Unknown => None,
        }
    }
}

/// A named parameter in declaration order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParameterFact {
    pub name: String,
    pub ty: Type,
    pub default: ParameterDefault,
    pub span: SourceSpan,
}

/// One source member, distinct from body and cross-reference facts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MemberFact {
    pub symbol: Symbol,
    pub kind: MemberKind,
    pub ty: Type,
    pub parameters: Vec<ParameterFact>,
    pub flags: Vec<String>,
    pub initial_literal: Option<String>,
    pub span: SourceSpan,
}

/// State declaration, including the runtime startup state marker.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StateFact {
    pub name: String,
    pub auto: bool,
    pub span: SourceSpan,
}

/// Source declaration with a resolved type and original location.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeclarationFact {
    pub symbol: Symbol,
    pub ty: Type,
    pub span: SourceSpan,
}

/// Owned partial semantic model. Error facts coexist with valid sibling facts.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Script {
    pub dialect: folio_papyrus::PapyrusDialect,
    pub name: Option<NameRef>,
    pub parent: Option<NameRef>,
    pub flags: Vec<String>,
    pub members: Vec<MemberFact>,
    /// Resolved ancestor and SDK member shapes needed by code generation.
    pub external_members: Vec<MemberFact>,
    /// Typed shapes for members reached through other script instances or imports.
    pub referenced_members: Vec<MemberFact>,
    pub states: Vec<StateFact>,
    pub declarations: Vec<DeclarationFact>,
    pub bodies: Vec<Body>,
}

impl Script {
    /// Walk the authoritative facts in their owning body without copying subtrees.
    pub fn expressions(&self) -> impl Iterator<Item = (&Body, &ExpressionFact)> {
        self.bodies
            .iter()
            .flat_map(|body| body.nodes.expressions().map(move |expr| (body, expr)))
    }

    /// Finds the innermost typed expression covering a source byte offset.
    pub fn expression_at(&self, offset: usize) -> Option<(&Body, &ExpressionFact)> {
        self.expressions()
            .filter(|(_, fact)| fact.span.range.start <= offset && offset < fact.span.range.end)
            .min_by_key(|(_, fact)| fact.span.range.end - fact.span.range.start)
    }
}
