//! Target choices for constructs whose representation depends on the VM.
use super::TargetAbi;

/// Semantic operations that need a target decision beyond ordinary typed opcodes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Feature {
    StateMethods,
    AutoProperty,
    ReadOnlyProperty,
    ParentDispatch,
    ArrayCreation,
    ArrayLength,
    ArraySearch,
    IntegerRemainder,
    FloatRemainder,
    ImplicitConversion,
    UnaryPlus,
    ShortCircuitBoolean,
    CompoundAssignment,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Rewrite {
    StateCallbacks,
    ConstantGetter,
    ExplicitCast,
    Identity,
    ConditionalBranch,
    ReadComputeWrite,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Implementation {
    Direct,
    Lowered(Rewrite),
}

/// Constructed only by target selection. A rejected use cannot enter a build plan.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
pub struct Selection {
    feature: Feature,
    implementation: Implementation,
}

impl Selection {
    pub const fn feature(self) -> Feature { self.feature }

    pub const fn implementation(self) -> Implementation { self.implementation }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unsupported {
    FloatRemainder,
}

impl TargetAbi {
    /// Select a verified representation or reject the operation at its source.
    ///
    /// # Errors
    /// Returns the reason a feature cannot be represented on this ABI.
    pub const fn select(self, feature: Feature) -> Result<Selection, Unsupported> {
        use Feature::{
            ArrayCreation, ArrayLength, ArraySearch, AutoProperty, CompoundAssignment,
            FloatRemainder, ImplicitConversion, IntegerRemainder, ParentDispatch, ReadOnlyProperty,
            ShortCircuitBoolean, StateMethods, UnaryPlus,
        };
        use Implementation::{Direct, Lowered};

        let implementation = match self {
            Self::SkyrimSe => match feature {
                AutoProperty | ParentDispatch | ArrayCreation | ArrayLength | ArraySearch
                | IntegerRemainder => Direct,
                StateMethods => Lowered(Rewrite::StateCallbacks),
                ReadOnlyProperty => Lowered(Rewrite::ConstantGetter),
                ImplicitConversion => Lowered(Rewrite::ExplicitCast),
                UnaryPlus => Lowered(Rewrite::Identity),
                ShortCircuitBoolean => Lowered(Rewrite::ConditionalBranch),
                CompoundAssignment => Lowered(Rewrite::ReadComputeWrite),
                FloatRemainder => return Err(Unsupported::FloatRemainder),
            },
        };
        Ok(Selection {
            feature,
            implementation,
        })
    }
}
