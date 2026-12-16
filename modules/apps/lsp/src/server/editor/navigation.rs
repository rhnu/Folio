//! Rich hover, definition locations, and project-wide navigation.
use folio_hir::MemberNamespace;

use super::{
    QueryContext, QueryResult, Symbol, Value, json, parse_position, presentation, range_json,
    requests,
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
        if method == "textDocument/documentHighlight" {
            let Some((file, byte)) = self.at(params) else {
                return Ok(json!([]));
            };
            let positions = view.positions(file).expect("project source");
            return Ok(Value::Array(folio_ide::document_highlights(view, file, byte).iter().filter_map(|span| {
                Some(json!({"range":range_json(positions.range(span.range, self.encoding)?),"kind":1}))
            }).collect()));
        }
        let Some(symbol) = self.occurrence(params) else {
            return Ok(Value::Null);
        };
        let result = match method {
            "textDocument/definition" | "textDocument/declaration" => {
                self.declaration_location(&symbol).unwrap_or(Value::Null)
            },
            "textDocument/references" => Value::Array(
                self.locations(&folio_ide::references_of(
                    view,
                    &symbol,
                    params["context"]["includeDeclaration"]
                        .as_bool()
                        .unwrap_or(false),
                )),
            ),
            "textDocument/implementation" => Value::Array(self.implementation_locations(&symbol)),
            _ => Value::Null,
        };
        Ok(result)
    }

    fn declaration_prefix(&self, owner: &str) -> String {
        let origin =
            requests::symbol_origin(self.project.resolved.metadata(), owner).unwrap_or_default();
        format!(
            "; {owner} · {}\n; Read-only API of the selected provider.\n\n",
            origin.replace(['\r', '\n'], " "),
        )
    }

    pub(super) fn declaration_text(&self, owner: &str) -> Option<String> {
        let document = folio_ide::declaration_document(&self.project.view, owner)?;
        let mut text = self.declaration_prefix(owner);
        text.push_str(&document.text);
        Some(text)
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
            return self.source_location(span);
        }
        let owner = folio_ide::symbol_script(symbol)?;
        if let Some((path, text)) = self.project.declaration_source(owner)
            && let Some(range) = view
                .psc_document(owner, text, self.project.resolved.context().dialect)
                .declaration_range(symbol, self.encoding)
        {
            return Some(json!({"uri":self.opened.uri(&path)?,"range":range_json(range)}));
        }
        if !self.virtual_documents {
            return None;
        }
        let document = folio_ide::declaration_document(view, owner)?;
        let mut range = document.declaration_range(symbol, self.encoding)?;
        // The project-specific provenance ends on a line boundary, so it only
        // shifts line numbers in the shared API document.
        let lines = u32::try_from(self.declaration_prefix(owner).lines().count()).ok()?;
        range.start.line = range.start.line.checked_add(lines)?;
        range.end.line = range.end.line.checked_add(lines)?;
        Some(
            json!({"uri":presentation::virtual_uri(&self.project_id,owner),"range":range_json(range)}),
        )
    }

    fn hover(&self, params: &Value) -> Option<Value> {
        let view = &self.project.view;
        let uri = params["textDocument"]["uri"].as_str()?;
        let dialect = self.project.resolved.context().dialect;
        let (item, range) = if let Some((file, byte)) = self.at(params) {
            let item = folio_ide::hover(view, file, byte)?;
            let range = view
                .positions(file)?
                .range(item.span?.range, self.encoding)?;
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
        if self.commands
            && let Some(owner) = folio_ide::symbol_script(symbol)
            && !matches!(symbol, Symbol::Script(_))
            && let Some(location) = self.declaration_location(&Symbol::Script(owner.into()))
        {
            links.push(presentation::command_link(
                "Owning script",
                "folio.openLocation",
                &json!([location["uri"], location["range"]]),
            ));
        }
        if self.commands {
            // The command resolves the locations only after a click, against the
            // project and generation that produced this hover.
            let args = json!([
                params["textDocument"]["uri"],
                params["position"],
                self.project_id,
                self.generation
            ]);
            links.push(presentation::command_link(
                "Find project references",
                "folio.showReferences",
                &args,
            ));
            if matches!(
                symbol,
                Symbol::Script(_)
                    | Symbol::Member {
                        namespace: MemberNamespace::Callable,
                        ..
                    }
                    | Symbol::StateMember { .. }
            ) {
                links.push(presentation::command_link(
                    "Find implementations",
                    "folio.showImplementations",
                    &args,
                ));
            }
        }
        links
    }
}
