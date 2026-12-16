//! Optional protocol support negotiated during initialization.
use serde_json::Value;

#[derive(Clone, Default)]
pub(super) struct Presentation {
    pub markdown: bool,
    pub commands: bool,
    pub declaration_documents: bool,
}

#[derive(Clone, Default)]
pub(super) struct Refresh {
    pub semantic_tokens: bool,
    pub code_lens: bool,
    pub inlay_hint: bool,
}

#[derive(Clone, Default)]
pub(super) struct Client {
    pub status: bool,
    pub dynamic_watches: bool,
    pub presentation: Presentation,
    pub refresh: Refresh,
}

impl Client {
    /// Unsupported or malformed capabilities stay disabled.
    pub(super) fn read(params: &Value) -> Self {
        let options = &params["initializationOptions"]["folio"];
        let workspace = &params["capabilities"]["workspace"];
        let watches = &workspace["didChangeWatchedFiles"];
        Self {
            status: options["status"].as_bool() == Some(true),
            dynamic_watches: watches["dynamicRegistration"].as_bool() == Some(true)
                && watches["relativePatternSupport"].as_bool() == Some(true),
            presentation: Presentation {
                commands: options["clientCommands"].as_bool() == Some(true),
                declaration_documents: options["declarationDocuments"].as_bool() == Some(true),
                markdown: params["capabilities"]["textDocument"]["hover"]["contentFormat"]
                    .as_array()
                    .is_some_and(|formats| {
                        formats
                            .iter()
                            .any(|format| format.as_str() == Some("markdown"))
                    }),
            },
            refresh: Refresh {
                semantic_tokens: workspace["semanticTokens"]["refreshSupport"].as_bool()
                    == Some(true),
                code_lens: workspace["codeLens"]["refreshSupport"].as_bool() == Some(true),
                inlay_hint: workspace["inlayHint"]["refreshSupport"].as_bool() == Some(true),
            },
        }
    }
}

#[cfg(test)]
mod tests;

pub(super) fn initialize(
    output: &crate::protocol::Output,
    encoding: folio_ide::PositionEncoding,
    id: &Value,
) -> Result<(), crate::LspError> {
    use folio_ide::PositionEncoding;
    use serde_json::json;

    use crate::protocol::send;
    let name = match encoding {
        PositionEncoding::Utf8 => "utf-8",
        PositionEncoding::Utf16 => "utf-16",
    };
    {
        send(
            output,
            &json!({"jsonrpc":"2.0","id":id,"result":{"capabilities":{"positionEncoding":name,"textDocumentSync":{"openClose":true,"change":2,"save":{"includeText":false}},"hoverProvider":true,"definitionProvider":true,"declarationProvider":true,"implementationProvider":true,"referencesProvider":true,"documentHighlightProvider":true,"workspaceSymbolProvider":true,"completionProvider":{"triggerCharacters":[".","("],"resolveProvider":true},"renameProvider":{"prepareProvider":true},"codeLensProvider":{"resolveProvider":true},"inlayHintProvider":true,"documentSymbolProvider":true,"signatureHelpProvider":{"triggerCharacters":["(",","],"retriggerCharacters":[","]},"semanticTokensProvider":{"legend":{"tokenTypes":["class","type","namespace","function","method","event","property","variable","parameter"],"tokenModifiers":["declaration","readonly"]},"full":true},"documentFormattingProvider":true},"serverInfo":{"name":"Folio","version":env!("CARGO_PKG_VERSION")}}}),
        )?;
    }
    tracing::info!(encoding = name, "LSP initialized");
    Ok(())
}
