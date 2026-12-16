//! Validated source language rules and generation targets, independent of projects.

mod flags;
mod papyrus;

pub use flags::{FlagScope, StandardFlag, UserFlag, UserFlagError};
pub use papyrus::PapyrusDialect;

/// Members in different namespaces may share the same case-insensitive name.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum MemberNamespace {
    Callable,
    Property,
    Variable,
}

/// A VM and ABI contract independent of installed SDK declarations.
#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize)]
pub struct TargetProfile {
    pub id: &'static str,
    pub pex_major: u8,
    pub pex_minor: u8,
    pub max_array_length: u32,
    /// Local state table capacity, including the implicit empty state.
    pub max_states: usize,
    /// Own storage and its initial values share the same per-class bound.
    pub max_variables: usize,
    pub max_properties: usize,
    pub max_global_functions: usize,
    pub max_empty_state_members: usize,
    pub max_named_state_members: usize,
    /// Parameters and locals, including compiler temporaries, in one descriptor table.
    pub max_frame_slots: usize,
    /// Actual arguments in a packed call after filling defaults.
    pub max_call_arguments: usize,
    pub max_user_flag_bit: u8,
}

impl TargetProfile {
    /// Skyrim Special Edition uses the Skyrim Papyrus ABI and PEX 3.2 layout.
    pub const fn skyrim_se() -> Self {
        Self {
            id: "skyrim-se",
            pex_major: 3,
            pex_minor: 2,
            max_array_length: 128,
            max_states: 128,
            max_variables: 1023,
            max_properties: 1023,
            max_global_functions: 511,
            max_empty_state_members: 2047,
            max_named_state_members: 511,
            max_frame_slots: u16::MAX as usize,
            max_call_arguments: 511,
            max_user_flag_bit: 31,
        }
    }

    /// Resolve only targets with an implemented code generator.
    pub fn from_name(name: &str) -> Option<Self> {
        let skyrim = Self::skyrim_se();
        name.eq_ignore_ascii_case(skyrim.id).then_some(skyrim)
    }

    /// Only source and target pairs with a complete lowering may be selected.
    pub fn accepts(&self, dialect: PapyrusDialect) -> bool {
        match dialect {
            PapyrusDialect::Skyrim => self.id == Self::skyrim_se().id,
        }
    }
}
