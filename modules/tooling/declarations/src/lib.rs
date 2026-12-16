//! Deterministic declaration extraction from supplied Papyrus source text.

// Share the in-memory public API fixtures with the unit-only verification target.
#[cfg(test)]
extern crate self as folio_declaration_tools;

use std::collections::{BTreeMap, BTreeSet};

use folio_format_declarations::{
    DeclarationBundle, DecodeError, FORMAT, Member, MemberData, Origin, Parameter,
    ParameterDefault, PropertyAccess, SCHEMA_VERSION, Script, SourceLocation, State, validate,
};
use folio_format_pex::PexReadError;
use folio_papyrus::{
    Declaration, PapyrusDialect, SyntaxKind, SyntaxNode, declaration_documentation, declarations,
    parse,
};

mod pex;
pub use pex::{ExtractedPex, PexInput, extract_pex};

/// A source snapshot whose path is relative to the supplied source root.
#[derive(Clone, Copy)]
pub struct SourceInput<'a> {
    pub path: &'a str,
    pub text: &'a str,
}

/// The project chooses the source dialect independently of the input's provenance.
#[derive(Clone, Copy)]
pub struct GenerationOptions<'a> {
    pub source: &'a str,
    pub dialect: PapyrusDialect,
}

impl GenerationOptions<'_> {
    fn bundle(
        self,
        input_digest: blake3::Hash,
        scripts: Vec<Script>,
    ) -> Result<DeclarationBundle, GenerationError> {
        let bundle = DeclarationBundle {
            format: FORMAT.into(),
            schema: SCHEMA_VERSION,
            profile: self.dialect.declaration_profile().into(),
            origin: Origin {
                source: self.source.into(),
                input_digest: Some(input_digest.to_hex().to_string()),
            },
            scripts,
        };
        validate(&bundle).map_err(GenerationError::Declarations)?;
        Ok(bundle)
    }
}

#[derive(Debug)]
pub enum GenerationError {
    Input { path: String, reason: String },
    Pex { path: String, cause: PexReadError },
    Declarations(DecodeError),
}

impl std::fmt::Display for GenerationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Input { path, reason } => write!(f, "{path}: {reason}"),
            Self::Pex { path, cause } => write!(f, "{path}: {cause}"),
            Self::Declarations(cause) => write!(f, "invalid generated declarations: {cause}"),
        }
    }
}

impl std::error::Error for GenerationError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Pex { cause, .. } => Some(cause),
            Self::Declarations(cause) => Some(cause),
            Self::Input { .. } => None,
        }
    }
}

/// Produce a portable snapshot without reading the filesystem or resolving types.
/// # Errors
/// Returns an error for invalid paths, declaration headers, duplicate APIs, or an invalid output bundle.
pub fn generate(
    options: GenerationOptions<'_>,
    sources: &[SourceInput<'_>],
) -> Result<DeclarationBundle, GenerationError> {
    let mut sorted = sources.iter().collect::<Vec<_>>();
    sorted.sort_by(|a, b| a.path.cmp(b.path));
    let mut digest = blake3::Hasher::new();
    let mut scripts = Vec::with_capacity(sorted.len());
    let mut paths = BTreeSet::new();
    for input in sorted {
        if input.path.is_empty()
            || input.path.starts_with('/')
            || input.path.starts_with('\\')
            || input.path.contains('\\')
            || input
                .path
                .split('/')
                .any(|part| part.is_empty() || part == ".." || part == ".")
        {
            return Err(error(
                input.path,
                "source path must be a portable relative path",
            ));
        }
        if !paths.insert(input.path.to_ascii_lowercase()) {
            return Err(error(input.path, "duplicate source path"));
        }
        digest_input(&mut digest, input.path, input.text.as_bytes());
        scripts.push(extract(input, options.dialect)?);
    }
    scripts.sort_by(|a, b| {
        a.name
            .to_ascii_lowercase()
            .cmp(&b.name.to_ascii_lowercase())
    });
    let bundle = options.bundle(digest.finalize(), scripts)?;
    tracing::info!(source = %bundle.origin.source, scripts = bundle.scripts.len(), "generated declarations");
    Ok(bundle)
}

fn digest_input(digest: &mut blake3::Hasher, path: &str, bytes: &[u8]) {
    digest.update(&(path.len() as u64).to_le_bytes());
    digest.update(path.as_bytes());
    digest.update(&(bytes.len() as u64).to_le_bytes());
    digest.update(bytes);
}

fn error(path: &str, reason: impl Into<String>) -> GenerationError {
    GenerationError::Input {
        path: path.to_owned(),
        reason: reason.into(),
    }
}

fn extract(input: &SourceInput<'_>, dialect: PapyrusDialect) -> Result<Script, GenerationError> {
    let parsed = parse(input.text, dialect);
    validate_headers(input, &parsed)?;
    let summaries = declarations(&parsed)
        .into_iter()
        .map(|item| (item.range.start, item.declaration))
        .collect::<BTreeMap<_, _>>();
    let root = parsed.syntax();
    let mut script = None;
    let mut imports = Vec::new();
    let mut members = Vec::new();
    let mut states = Vec::new();
    for node in root.children() {
        match node.kind() {
            SyntaxKind::ScriptDecl => {
                if script.is_some() {
                    return Err(error(input.path, "multiple ScriptName declarations"));
                }
                script = Some(extract_header(&summaries, &node, input)?);
            },
            SyntaxKind::ImportDecl => {
                if let Declaration::Import { name } = declaration(&summaries, &node, input.path)? {
                    imports.push(name.clone());
                }
            },
            SyntaxKind::FunctionDecl
            | SyntaxKind::EventDecl
            | SyntaxKind::PropertyDecl
            | SyntaxKind::VariableDecl => {
                members.push(member(&summaries, &node, input.path)?);
            },
            SyntaxKind::StateDecl => {
                extract_state(&summaries, &node, input.path, &mut states)?;
            },
            SyntaxKind::Error => {
                return Err(error(input.path, "unsupported top-level declaration"));
            },
            _ => {},
        }
    }
    let (name, parent, flags, documentation, source) =
        script.ok_or_else(|| error(input.path, "missing ScriptName declaration"))?;
    let mut member_names = BTreeSet::new();
    for member in &members {
        if !member_names.insert((member.name.to_ascii_lowercase(), member.kind().namespace())) {
            return Err(error(
                input.path,
                format!("duplicate root member {}", member.name),
            ));
        }
    }
    for state in &states {
        let mut state_names = BTreeSet::new();
        for member in &state.members {
            if !state_names.insert((member.name.to_ascii_lowercase(), member.kind().namespace())) {
                return Err(error(
                    input.path,
                    format!("duplicate member {} in state {}", member.name, state.name),
                ));
            }
        }
    }
    tracing::debug!(
        path = input.path,
        members = members.len(),
        states = states.len(),
        parse_errors = parsed.errors.len(),
        "extracted script declarations"
    );
    Ok(Script {
        name,
        documentation,
        parent,
        is_native: false,
        flags,
        imports,
        members,
        states,
        source: Some(source),
    })
}

/// Dependency bodies may be unavailable; declaration headers still must be valid.
fn validate_headers(
    input: &SourceInput<'_>,
    parsed: &folio_papyrus::Parse,
) -> Result<(), GenerationError> {
    let body_ranges = parsed
        .syntax()
        .descendants()
        .filter(|node| {
            node.kind() == SyntaxKind::Block
                && node.parent().is_some_and(|parent| {
                    matches!(
                        parent.kind(),
                        SyntaxKind::FunctionDecl | SyntaxKind::EventDecl
                    )
                })
        })
        .map(|node| node.text_range())
        .collect::<Vec<_>>();
    if let Some(cause) = parsed.errors.iter().find(|cause| {
        !body_ranges.iter().any(|range| {
            usize::from(range.start()) <= cause.range.start
                && cause.range.start < usize::from(range.end())
        })
    }) {
        let (line, column) = line_column(input.text, cause.range.start);
        return Err(error(
            input.path,
            format!(
                "{line}:{column}: invalid declaration syntax: {}",
                cause.message
            ),
        ));
    }
    if let Some(cause) = folio_papyrus::validate_declarations(parsed, None).first() {
        let (line, column) = line_column(input.text, cause.range.start);
        return Err(error(
            input.path,
            format!("{line}:{column}: {}: {}", cause.code, cause.message),
        ));
    }
    Ok(())
}

type ScriptHeader = (
    String,
    Option<String>,
    Vec<String>,
    Option<String>,
    SourceLocation,
);

fn extract_header(
    summaries: &BTreeMap<usize, Declaration>,
    node: &SyntaxNode,
    input: &SourceInput<'_>,
) -> Result<ScriptHeader, GenerationError> {
    let Declaration::Script {
        name,
        parent,
        flags,
    } = declaration(summaries, node, input.path)?
    else {
        return Err(error(input.path, "invalid ScriptName declaration"));
    };
    let basename = input
        .path
        .rsplit('/')
        .next()
        .unwrap_or(input.path)
        .rsplit_once('.')
        .filter(|(_, extension)| extension.eq_ignore_ascii_case("psc"))
        .map(|(basename, _)| basename)
        .ok_or_else(|| error(input.path, "expected .psc source file"))?;
    if !name.eq_ignore_ascii_case(basename) {
        return Err(error(
            input.path,
            format!("ScriptName {name} differs from file name {basename}"),
        ));
    }
    let (line, column) = line_column(input.text, usize::from(node.text_range().start()));
    Ok((
        name.clone(),
        parent.clone(),
        flags.clone(),
        declaration_documentation(node),
        SourceLocation {
            path: input.path.to_owned(),
            line,
            column,
        },
    ))
}

fn extract_state(
    summaries: &BTreeMap<usize, Declaration>,
    node: &SyntaxNode,
    path: &str,
    states: &mut Vec<State>,
) -> Result<(), GenerationError> {
    let Declaration::State { name, flags } = declaration(summaries, node, path)? else {
        return Err(error(path, "invalid State declaration"));
    };
    let mut state_members = Vec::new();
    for child in node
        .children()
        .filter(|child| child.kind() == SyntaxKind::Block)
        .flat_map(|block| block.children())
    {
        match child.kind() {
            SyntaxKind::FunctionDecl | SyntaxKind::EventDecl => {
                state_members.push(member(summaries, &child, path)?);
            },
            SyntaxKind::Error => {
                return Err(error(
                    path,
                    format!("unsupported declaration in state {name}"),
                ));
            },
            _ => {},
        }
    }
    if let Some(existing) = states
        .iter_mut()
        .find(|state: &&mut State| state.name.eq_ignore_ascii_case(name))
    {
        existing.auto |= flags.iter().any(|flag| flag == "auto");
        if existing.documentation.is_none() {
            existing.documentation = declaration_documentation(node);
        }
        existing.members.extend(state_members);
    } else {
        states.push(State {
            name: name.clone(),
            documentation: declaration_documentation(node),
            auto: flags.iter().any(|flag| flag == "auto"),
            members: state_members,
        });
    }
    Ok(())
}

fn declaration<'a>(
    summaries: &'a BTreeMap<usize, Declaration>,
    node: &SyntaxNode,
    path: &str,
) -> Result<&'a Declaration, GenerationError> {
    summaries
        .get(&usize::from(node.text_range().start()))
        .ok_or_else(|| error(path, format!("incomplete {:?} signature", node.kind())))
}

fn member(
    summaries: &BTreeMap<usize, Declaration>,
    node: &SyntaxNode,
    path: &str,
) -> Result<Member, GenerationError> {
    let (name, flags, data) = match declaration(summaries, node, path)? {
        Declaration::Function {
            name,
            return_type,
            parameters,
            modifiers,
        } => (
            name,
            modifiers,
            MemberData::Function {
                return_type: return_type.clone(),
                global: modifiers.iter().any(|flag| flag == "global"),
                native: modifiers.iter().any(|flag| flag == "native"),
                parameters: parameters.iter().map(parameter).collect(),
            },
        ),
        Declaration::Event {
            name,
            parameters,
            modifiers,
        } => (
            name,
            modifiers,
            MemberData::Event {
                native: modifiers.iter().any(|flag| flag == "native"),
                parameters: parameters.iter().map(parameter).collect(),
            },
        ),
        Declaration::Property { name, ty, flags } => (
            name,
            flags,
            MemberData::Property {
                ty: ty.clone(),
                access: property_access(summaries, node, path, flags)?,
                initial_literal: initial_literal(node, path)?,
            },
        ),
        Declaration::Variable { name, ty, flags } => (
            name,
            flags,
            MemberData::Variable {
                ty: ty.clone(),
                initial_literal: initial_literal(node, path)?,
            },
        ),
        _ => return Err(error(path, "unexpected declaration kind")),
    };
    Ok(Member {
        name: name.clone(),
        documentation: declaration_documentation(node),
        flags: flags.clone(),
        data,
    })
}

fn initial_literal(node: &SyntaxNode, path: &str) -> Result<Option<String>, GenerationError> {
    folio_papyrus::declaration_initializer(node)
        .map(|value| {
            folio_papyrus::constant_literal_text(&value)
                .ok_or_else(|| error(path, "invalid declaration initializer"))
        })
        .transpose()
}

/// Only direct property-body functions describe manual accessor permissions.
fn property_access(
    summaries: &BTreeMap<usize, Declaration>,
    node: &SyntaxNode,
    path: &str,
    flags: &[String],
) -> Result<PropertyAccess, GenerationError> {
    if flags.iter().any(|flag| flag == "autoreadonly") {
        return Ok(PropertyAccess::AutoReadOnly);
    }
    if flags.iter().any(|flag| flag == "auto") {
        return Ok(PropertyAccess::Auto);
    }
    let mut readable = false;
    let mut writable = false;
    for child in node
        .children()
        .filter(|child| child.kind() == SyntaxKind::Block)
        .flat_map(|block| block.children())
        .filter(|child| child.kind() == SyntaxKind::FunctionDecl)
    {
        let Declaration::Function { name, .. } = declaration(summaries, &child, path)? else {
            return Err(error(path, "invalid property accessor"));
        };
        readable |= name.eq_ignore_ascii_case("get");
        writable |= name.eq_ignore_ascii_case("set");
    }
    Ok(PropertyAccess::Manual { readable, writable })
}

fn parameter(source: &folio_papyrus::Parameter) -> Parameter {
    Parameter {
        name: source.name.clone(),
        ty: source.ty.clone(),
        default: source
            .default
            .clone()
            .map_or(ParameterDefault::Required, ParameterDefault::Literal),
    }
}

fn line_column(text: &str, byte: usize) -> (u32, u32) {
    let prefix = &text[..byte];
    let line = u32::try_from(prefix.bytes().filter(|byte| *byte == b'\n').count())
        .expect("parsed source fits Rowan offsets")
        + 1;
    let column = u32::try_from(prefix.rsplit('\n').next().unwrap_or("").chars().count())
        .expect("parsed source fits Rowan offsets")
        + 1;
    (line, column)
}

#[cfg(test)]
mod tests;
