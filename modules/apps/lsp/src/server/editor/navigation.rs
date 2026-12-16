//! Rich hover, definition locations, and project-wide navigation.
use super::{
    QueryContext, QueryResult, Symbol, TextRange, Value, json, parse_position, path_to_uri,
    presentation, range_json, requests,
};

impl QueryContext {
    pub(super) fn navigation(&self, method: &str, params: &Value) -> QueryResult {
        let view = &self.project.view;
        if method == "folio/declarationContent" {
            let Some(owner) = params["uri"].as_str().and_then(presentation::virtual_owner) else {
                return Err((-32602, "invalid declaration document URI".into()));
            };
            return Ok(self.declaration_text(&owner).map_or(
                Value::Null,
                |text| json!({"text":text,"languageId":"papyrus"}),
            ));
        }
        if method == "textDocument/hover" {
            return Ok(self.hover(params).unwrap_or(Value::Null));
        }
        let Some(symbol) = self.occurrence(params) else {
            return Ok(Value::Null);
        };
        let result = match method {
            "textDocument/definition" | "textDocument/declaration" => {
                self.declaration_location(&symbol).unwrap_or(Value::Null)
            },
            "textDocument/references" => json!(
                self.locations(&folio_ide::references_of(
                    view,
                    &symbol,
                    params["context"]["includeDeclaration"]
                        .as_bool()
                        .unwrap_or(false)
                ))
            ),
            "textDocument/implementation" => json!(self.implementation_locations(&symbol)),
            "textDocument/documentHighlight" => {
                let Some((file, byte)) = self.at(params) else {
                    return Ok(json!([]));
                };
                let text = view.analysis.text(file).unwrap_or("");
                json!(folio_ide::document_highlights(view, file, byte).iter().filter_map(|span| {
                    Some(json!({"range":range_json(folio_ide::range(text, span.range, self.encoding)?),"kind":1}))
                }).collect::<Vec<_>>())
            },
            _ => Value::Null,
        };
        Ok(result)
    }

    pub(super) fn declaration_text(&self, owner: &str) -> Option<String> {
        let document = folio_ide::declaration_document(&self.project.view, owner)?;
        let origin =
            requests::symbol_origin(self.project.resolved.metadata(), owner).unwrap_or_default();
        Some(format!(
            "; {owner} · {}\n; Read-only API of the selected provider.\n\n{}",
            origin.replace(['\r', '\n'], " "),
            document.text
        ))
    }

    pub(super) fn implementation_locations(&self, symbol: &Symbol) -> Vec<Value> {
        folio_ide::implementation_symbols(&self.project.view, symbol)
            .iter()
            .filter_map(|symbol| self.declaration_location(symbol))
            .collect()
    }

    pub(super) fn declaration_location(&self, symbol: &Symbol) -> Option<Value> {
        let view = &self.project.view;
        if let Some(span) = folio_ide::definition_of(view, symbol) {
            return presentation::source_location(view, span, self.encoding);
        }
        let owner = folio_ide::symbol_script(symbol)?;
        if let Some((path, text)) = self.project.declaration_source(owner)
            && let Some(range) = folio_ide::external_declaration_range(
                &text,
                symbol,
                self.project.resolved.context().dialect,
            )
        {
            return Some(
                json!({"uri":path_to_uri(&path),"range":range_json(folio_ide::range(&text, range, self.encoding)?)}),
            );
        }
        if !self.virtual_documents {
            return None;
        }
        let document = folio_ide::declaration_document(view, owner)?;
        let text = self.declaration_text(owner)?;
        let prefix = text.len().checked_sub(document.text.len())?;
        let range = document
            .declarations
            .iter()
            .find(|(candidate, _)| same_symbol(candidate, symbol))
            .map(|(_, range)| TextRange {
                start: range.start + prefix,
                end: range.end + prefix,
            })?;
        Some(
            json!({"uri":presentation::virtual_uri(owner),"range":range_json(folio_ide::range(&text, range, self.encoding)?)}),
        )
    }

    fn hover(&self, params: &Value) -> Option<Value> {
        let view = &self.project.view;
        let uri = params["textDocument"]["uri"].as_str()?;
        let dialect = self.project.resolved.context().dialect;
        let (item, range) = if let Some((file, byte)) = self.at(params) {
            let item = folio_ide::hover(view, file, byte)?;
            let range =
                folio_ide::range(view.analysis.text(file)?, item.span?.range, self.encoding)?;
            (item, range)
        } else {
            let text = self.document_source(uri)?;
            let byte =
                folio_ide::offset(&text, parse_position(&params["position"])?, self.encoding)?;
            if let Some(symbol) = self.external_symbol(uri, &text, byte)
                && let Some(item) = folio_ide::hover_symbol(view, &symbol)
            {
                let token = folio_papyrus::lex(&text, dialect)
                    .into_iter()
                    .find(|token| token.range.start <= byte && byte < token.range.end)?;
                (item, folio_ide::range(&text, token.range, self.encoding)?)
            } else {
                let (item, range) = folio_ide::language_hover(&text, dialect, byte)?;
                (item, folio_ide::range(&text, range, self.encoding)?)
            }
        };
        let origin = item
            .owner_script
            .as_ref()
            .and_then(|owner| requests::symbol_origin(self.project.resolved.metadata(), owner));
        let links = if self.settings.hover.details {
            item.symbol
                .as_ref()
                .map_or_else(Vec::new, |symbol| self.hover_links(params, symbol))
        } else {
            Vec::new()
        };
        Some(json!({
            "contents":{"kind":if self.markdown { "markdown" } else { "plaintext" },
                "value":presentation::hover_text(&item,origin.as_deref(),&self.settings,self.markdown,&links,dialect)},
            "range":range_json(range)
        }))
    }

    fn hover_links(&self, params: &Value, symbol: &Symbol) -> Vec<String> {
        let mut links = Vec::new();
        if let Some(location) = self.declaration_location(symbol) {
            if self.commands {
                links.push(presentation::command_link(
                    "Go to declaration",
                    "folio.openLocation",
                    &json!([location["uri"], location["range"]]),
                ));
            } else if let (Some(uri), Some(line), Some(character)) = (
                location["uri"].as_str(),
                location["range"]["start"]["line"].as_u64(),
                location["range"]["start"]["character"].as_u64(),
            ) {
                links.push(format!(
                    "[Go to declaration]({uri}#L{},{})",
                    line + 1,
                    character + 1
                ));
            }
        }
        if let Some(owner) = folio_ide::symbol_script(symbol)
            && !matches!(symbol, Symbol::Script(_))
            && let Some(location) = self.declaration_location(&Symbol::Script(owner.into()))
            && self.commands
        {
            links.push(presentation::command_link(
                "Owning script",
                "folio.openLocation",
                &json!([location["uri"], location["range"]]),
            ));
        }
        if self.commands {
            let view = &self.project.view;
            let references = folio_ide::references_of(view, symbol, false);
            let references = self.locations(&references);
            let implementations = self.implementation_locations(symbol);
            for (label, command, locations) in [
                ("project references", "folio.showReferences", references),
                (
                    "implementations",
                    "folio.showImplementations",
                    implementations,
                ),
            ] {
                if locations.is_empty() {
                    continue;
                }
                links.push(presentation::command_link(
                    &format!("{} {label}", locations.len()),
                    command,
                    &json!([params["textDocument"]["uri"], params["position"], locations]),
                ));
            }
        }
        links
    }
}

fn same_symbol(left: &Symbol, right: &Symbol) -> bool {
    match (left, right) {
        (Symbol::Script(left_script), Symbol::Script(right_script)) => {
            left_script.eq_ignore_ascii_case(right_script)
        },
        (
            Symbol::Member {
                script: left_script,
                name: left_scope,
            },
            Symbol::Member {
                script: right_script,
                name: right_scope,
            },
        ) => {
            left_script.eq_ignore_ascii_case(right_script)
                && left_scope.eq_ignore_ascii_case(right_scope)
        },
        (
            Symbol::StateMember {
                script: left_script,
                state: left_scope,
                name: left_name,
            },
            Symbol::StateMember {
                script: right_script,
                state: right_scope,
                name: right_name,
            },
        ) => {
            left_script.eq_ignore_ascii_case(right_script)
                && left_scope.eq_ignore_ascii_case(right_scope)
                && left_name.eq_ignore_ascii_case(right_name)
        },
        _ => left == right,
    }
}
