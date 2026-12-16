//! Source rules shared by syntax, declarations and editor services.

/// Only dialects with implemented source rules may enter a project.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PapyrusDialect {
    #[default]
    Skyrim,
}

impl PapyrusDialect {
    pub fn from_name(name: &str) -> Option<Self> {
        name.eq_ignore_ascii_case(Self::Skyrim.as_str())
            .then_some(Self::Skyrim)
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Skyrim => "skyrim",
        }
    }

    pub fn from_declaration_profile(profile: &str) -> Option<Self> {
        (profile == Self::Skyrim.declaration_profile()).then_some(Self::Skyrim)
    }

    pub const fn declaration_profile(self) -> &'static str {
        match self {
            Self::Skyrim => "papyrus-skyrim",
        }
    }

    /// Canonical display spellings in ASCII case-insensitive order.
    pub const fn keywords(self) -> &'static [&'static str] {
        match self {
            Self::Skyrim => &[
                "As",
                "Auto",
                "AutoReadOnly",
                "Bool",
                "Else",
                "ElseIf",
                "EndEvent",
                "EndFunction",
                "EndIf",
                "EndProperty",
                "EndState",
                "EndWhile",
                "Event",
                "Extends",
                "False",
                "Float",
                "Function",
                "Global",
                "If",
                "Import",
                "Int",
                "Length",
                "Native",
                "New",
                "None",
                "Parent",
                "Property",
                "Return",
                "ScriptName",
                "Self",
                "State",
                "String",
                "True",
                "While",
            ],
        }
    }

    pub fn is_keyword(self, name: &str) -> bool {
        self.keywords()
            .binary_search_by(|keyword| {
                keyword
                    .bytes()
                    .map(|byte| byte.to_ascii_lowercase())
                    .cmp(name.bytes().map(|byte| byte.to_ascii_lowercase()))
            })
            .is_ok()
    }

    /// Standard metadata flags remain legal names outside flag positions.
    pub fn is_identifier(self, name: &str) -> bool {
        name.starts_with(|ch: char| ch.is_ascii_alphabetic() || ch == '_')
            && name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
            && !self.is_keyword(name)
    }

    pub fn is_primitive(self, name: &str) -> bool {
        match self {
            Self::Skyrim => ["Bool", "Float", "Int", "String"]
                .iter()
                .any(|ty| name.eq_ignore_ascii_case(ty)),
        }
    }

    /// Validate a compact declaration type without recursively peeling dimensions.
    /// Return the original element spelling and whether the type is an array.
    pub fn type_shape(self, name: &str) -> Option<(&str, bool)> {
        let (element, array) = name
            .strip_suffix("[]")
            .map_or((name, false), |ty| (ty, true));
        (self.is_primitive(element) || self.is_identifier(element)).then_some((element, array))
    }
}

#[cfg(test)]
mod tests;
