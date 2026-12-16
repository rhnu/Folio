//! Explicit metadata flag definitions, independent of manifests and source syntax.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::{PapyrusDialect, TargetAbi};

/// A declaration category for metadata flags.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FlagScope {
    Script,
    Property,
    Variable,
    Function,
}

impl FlagScope {
    /// An Auto property can also supply metadata for its backing variable.
    pub fn accepts(self, scopes: &[Self], auto_property: bool) -> bool {
        scopes.contains(&self)
            || (self == Self::Property && auto_property && scopes.contains(&Self::Variable))
    }
}

/// A configured flag. An omitted bit is allocated deterministically before generation.
#[derive(Clone, Debug, Eq, Hash, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UserFlag {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bit: Option<u8>,
    #[serde(default = "all_scopes")]
    pub scopes: Vec<FlagScope>,
}

fn all_scopes() -> Vec<FlagScope> {
    vec![
        FlagScope::Script,
        FlagScope::Property,
        FlagScope::Variable,
        FlagScope::Function,
    ]
}

impl UserFlag {
    pub fn applies_to(&self, scope: FlagScope) -> bool { self.scopes.contains(&scope) }
}

impl From<String> for UserFlag {
    fn from(name: String) -> Self {
        Self {
            name,
            bit: None,
            scopes: all_scopes(),
        }
    }
}

impl From<&str> for UserFlag {
    fn from(name: &str) -> Self { name.to_owned().into() }
}

/// A standard flag's bit and legal storage locations. Auto properties may
/// route a variable flag to their backing field.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct StandardFlag {
    pub name: &'static str,
    pub bit: u8,
    pub scopes: &'static [FlagScope],
}

impl StandardFlag {
    pub fn applies_to(&self, scope: FlagScope) -> bool { self.scopes.contains(&scope) }
}

/// An invalid flag with its original position in the input list.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UserFlagError {
    pub index: usize,
    pub reason: String,
}

impl std::fmt::Display for UserFlagError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { f.write_str(&self.reason) }
}

impl std::error::Error for UserFlagError {}

impl TargetAbi {
    /// The receiving VM fixes the standard flag slots and the names in its flag table.
    pub const fn flag_dialect(self) -> PapyrusDialect {
        match self {
            Self::SkyrimSe => PapyrusDialect::Skyrim,
        }
    }
}

impl PapyrusDialect {
    pub const fn standard_flags(self) -> &'static [StandardFlag] {
        match self {
            Self::Skyrim => &[
                StandardFlag {
                    name: "Hidden",
                    bit: 0,
                    scopes: &[FlagScope::Script, FlagScope::Property],
                },
                StandardFlag {
                    name: "Conditional",
                    bit: 1,
                    scopes: &[FlagScope::Script, FlagScope::Variable],
                },
            ],
        }
    }

    pub fn standard_flag(self, name: &str) -> Option<&'static StandardFlag> {
        self.standard_flags()
            .iter()
            .find(|flag| flag.name.eq_ignore_ascii_case(name))
    }

    /// Validate names and scopes, then allocate free bits in canonical name order.
    ///
    /// # Errors
    /// Reports the original flag index on invalid names, duplicate names or bits,
    /// malformed scopes, out-of-range indexes or exhausted target capacity.
    pub fn resolve_user_flags(
        self,
        flags: &[UserFlag],
        maximum_bit: u8,
    ) -> Result<Vec<UserFlag>, UserFlagError> {
        let mut names = BTreeSet::new();
        let mut bits: BTreeSet<_> = self.standard_flags().iter().map(|flag| flag.bit).collect();
        for (index, flag) in flags.iter().enumerate() {
            let reject = |reason| UserFlagError { index, reason };
            if !self.is_identifier(&flag.name) || self.standard_flag(&flag.name).is_some() {
                return Err(reject(format!(
                    "flag {} must be an unreserved identifier",
                    flag.name
                )));
            }
            if !names.insert(flag.name.to_ascii_lowercase()) {
                return Err(reject(format!("duplicate flag {}", flag.name)));
            }
            if flag.scopes.is_empty()
                || flag.scopes.iter().copied().collect::<BTreeSet<_>>().len() != flag.scopes.len()
            {
                return Err(reject(format!(
                    "flag {} must have distinct, nonempty scopes",
                    flag.name
                )));
            }
            if let Some(bit) = flag.bit {
                if bit > maximum_bit {
                    return Err(reject(format!(
                        "flag {} bit must not exceed {maximum_bit}",
                        flag.name
                    )));
                }
                if !bits.insert(bit) {
                    return Err(reject(format!("duplicate or reserved flag bit {bit}")));
                }
            }
        }
        let mut resolved: Vec<_> = flags.iter().cloned().enumerate().collect();
        resolved.sort_by_cached_key(|(_, flag)| flag.name.to_ascii_lowercase());
        let mut available = (0..=maximum_bit).filter(|bit| !bits.contains(bit));
        for (index, flag) in &mut resolved {
            if flag.bit.is_none() {
                flag.bit = Some(available.next().ok_or_else(|| UserFlagError {
                    index: *index,
                    reason: format!("no available target bit for flag {}", flag.name),
                })?);
            }
            flag.scopes.sort();
        }
        Ok(resolved.into_iter().map(|(_, flag)| flag).collect())
    }
}

#[cfg(test)]
mod tests;
