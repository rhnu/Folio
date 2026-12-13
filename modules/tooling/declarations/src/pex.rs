//! Pure conversion of Skyrim PEX binaries into the API facts they actually retain.

use folio_format_declarations::{
    DeclarationBundle, FORMAT, Member, MemberData, Origin, PROFILE, Parameter, ParameterDefault,
    PropertyAccess, Script, State,
};
use folio_format_pex::{PexFile, PexFunction, PexTarget};

/// One binary and its directory-relative path; no filesystem access occurs here.
pub struct PexInput<'a> {
    pub path: &'a str,
    pub bytes: &'a [u8],
}

/// Converted API plus exact binary file for each script in bundle order.
pub struct ExtractedPex {
    pub bundle: DeclarationBundle,
    pub paths: Vec<String>,
}

/// Decode every object as one script, preserving PEX's callable ambiguity.
/// # Errors
/// Returns an error for malformed or unsupported PEX, empty inputs, or invalid recovered declarations.
pub fn extract_pex(source: &str, inputs: &[PexInput<'_>]) -> Result<ExtractedPex, String> {
    let mut sorted = inputs.iter().collect::<Vec<_>>();
    sorted.sort_by(|left, right| left.path.cmp(right.path));
    let mut digest = blake3::Hasher::new();
    let mut scripts = Vec::new();
    for input in sorted {
        digest.update(&(input.path.len() as u64).to_le_bytes());
        digest.update(input.path.as_bytes());
        digest.update(&(input.bytes.len() as u64).to_le_bytes());
        digest.update(input.bytes);
        let file = PexFile::read_from_slice(input.bytes)
            .map_err(|cause| format!("{}: {cause}", input.path))?;
        if file.target() != PexTarget::skyrim() {
            return Err(format!("{}: PEX target is not Skyrim", input.path));
        }
        let warnings = file.debug_warnings().count();
        if warnings > 0 {
            tracing::warn!(
                source,
                path = input.path,
                warnings,
                "inconsistent PEX debug mappings ignored during API extraction"
            );
        }
        for object in &file.objects {
            scripts.push((extract_object(&file, object), input.path.to_owned()));
        }
    }
    if scripts.is_empty() {
        return Err("PEX dependency contains no script objects".into());
    }
    scripts.sort_by_key(|(script, _)| script.name.to_ascii_lowercase());
    let (scripts, paths): (Vec<_>, Vec<_>) = scripts.into_iter().unzip();
    let bundle = DeclarationBundle {
        format: FORMAT.into(),
        schema: folio_format_declarations::SCHEMA_VERSION,
        profile: PROFILE.into(),
        origin: Origin {
            source: source.into(),
            input_digest: Some(digest.finalize().to_hex().to_string()),
        },
        scripts,
    };
    folio_format_declarations::validate(&bundle).map_err(|cause| cause.to_string())?;
    tracing::info!(
        source,
        scripts = bundle.scripts.len(),
        "extracted PEX declarations"
    );
    Ok(ExtractedPex { bundle, paths })
}

/// Recover the API of one validated Skyrim PEX object.
fn extract_object(file: &PexFile, object: &folio_format_pex::PexObject) -> Script {
    let name = string(file, object.name).to_owned();
    let parent = string(file, object.parent_class_name);
    let auto_state = string(file, object.auto_state_name);
    let mut members = Vec::new();
    let mut states = Vec::new();
    for variable in &object.variables {
        let variable_name = string(file, variable.name);
        // Generated auto-property storage has no independent source API.
        if variable_name.starts_with("::")
            || object
                .properties
                .iter()
                .any(|property| property.auto_var == Some(variable.name))
        {
            continue;
        }
        members.push(Member {
            name: variable_name.into(),
            documentation: None,
            flags: Vec::new(),
            data: MemberData::Variable {
                ty: string(file, variable.type_name).into(),
                initial_literal: None,
            },
        });
    }
    for property in &object.properties {
        members.push(Member {
            name: string(file, property.name).into(),
            documentation: documentation(file, property.documentation_string),
            flags: Vec::new(),
            data: MemberData::Property {
                ty: string(file, property.type_name).into(),
                access: if property.is_auto && property.is_readable && property.is_writable {
                    PropertyAccess::Auto
                } else if property.is_auto && property.is_readable && !property.is_writable {
                    PropertyAccess::AutoReadOnly
                } else {
                    PropertyAccess::Manual {
                        readable: property.is_readable,
                        writable: property.is_writable,
                    }
                },
                initial_literal: None,
            },
        });
    }
    for state in &object.states {
        let state_name = string(file, state.name);
        let functions = state
            .functions
            .iter()
            .map(|function| callable(file, function))
            .collect();
        if state_name.is_empty() {
            members.extend(functions);
        } else {
            states.push(State {
                name: state_name.into(),
                documentation: None,
                auto: state_name.eq_ignore_ascii_case(auto_state),
                members: functions,
            });
        }
    }
    Script {
        name,
        documentation: documentation(file, object.documentation_string),
        parent: (!parent.is_empty()).then(|| parent.into()),
        is_native: false,
        flags: Vec::new(),
        imports: Vec::new(),
        members,
        states,
        source: None,
    }
}

fn string(file: &PexFile, id: folio_format_pex::PexStringId) -> &str {
    file.resolve_string(id)
        .expect("PEX reader validated string IDs")
}

fn callable(file: &PexFile, function: &PexFunction) -> Member {
    let return_type = string(file, function.return_type_name);
    Member {
        name: string(file, function.name).into(),
        documentation: documentation(file, function.documentation_string),
        flags: Vec::new(),
        data: MemberData::UnknownCallable {
            return_type: (!return_type.eq_ignore_ascii_case("none")).then(|| return_type.into()),
            global: function.is_global,
            native: function.is_native,
            parameters: function
                .parameters
                .iter()
                .map(|parameter| Parameter {
                    name: string(file, parameter.name).into(),
                    ty: string(file, parameter.type_name).into(),
                    default: ParameterDefault::Unknown,
                })
                .collect(),
        },
    }
}

fn documentation(file: &PexFile, id: folio_format_pex::PexStringId) -> Option<String> {
    let text = string(file, id).trim();
    (!text.is_empty()).then(|| text.to_owned())
}
