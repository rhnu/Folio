//! Completion, signatures, lenses, hints, and verified workspace edits.
use folio_ide::PositionIndex;

use super::{
    Arc, BTreeMap, FileId, Instant, QueryContext, QueryResult, Symbol, TextRange, Value,
    empty_answer, json, presentation, range_json, requests,
};

impl QueryContext {
    pub(super) fn features(&self, method: &str, params: &Value) -> QueryResult {
        let view = &self.project.view;
        if method == "codeLens/resolve" {
            return self.resolve_lens(params);
        }
        if method == "completionItem/resolve" {
            return self.resolve_completion(params);
        }
        let uri = params["textDocument"]["uri"].as_str().unwrap_or("");
        let Some(file) = self.file(uri) else {
            if matches!(method, "textDocument/prepareRename" | "textDocument/rename") {
                return Err((
                    -32602,
                    "only verified project sources can be renamed".into(),
                ));
            }
            return Ok(empty_answer(method));
        };
        let positions = view.positions(file).expect("project source");
        let result = match method {
            "textDocument/completion" => return self.completion(params, file, &positions),
            "textDocument/signatureHelp" => {
                let Some((_, byte)) = self.at(params) else {
                    return Ok(Value::Null);
                };
                let Some(info) = folio_ide::signature_help(view, file, byte) else {
                    return Ok(Value::Null);
                };
                let parameters = info
                    .parameters
                    .iter()
                    .map(|label| json!({"label":label}))
                    .collect::<Vec<_>>();
                let mut signature = json!({"label":info.label,"parameters":parameters});
                if self.settings.hover.documentation
                    && let Some(documentation) = info.documentation
                {
                    signature["documentation"] = json!({"kind":"plaintext","value":documentation});
                }
                json!({"signatures":[signature],"activeSignature":0,"activeParameter":info.active_parameter})
            },
            "textDocument/documentSymbol" => {
                json!(
                    folio_ide::document_symbols(view, file)
                        .iter()
                        .filter_map(|item| requests::document_symbol_json(
                            &positions,
                            item,
                            self.encoding
                        ))
                        .collect::<Vec<_>>()
                )
            },
            "textDocument/semanticTokens/full" => {
                json!({"data":requests::encode_semantic_tokens(&positions,&folio_ide::semantic_tokens(view,file),self.encoding)})
            },
            "textDocument/codeLens" => self.lenses(file, uri, &positions),
            "textDocument/inlayHint" => return self.inlay_hints(params, file, &positions),
            "textDocument/prepareRename" => {
                let Some((_, byte)) = self.at(params) else {
                    return Err((-32602, "no editable symbol at position".into()));
                };
                let target = folio_ide::prepare_rename(view, file, byte)
                    .map_err(|error| (-32602, error.to_string()))?;
                json!({"range":range_json(positions.range(target.span.range,self.encoding).ok_or((-32602,"invalid rename range".into()))?),
                    "placeholder":target.placeholder})
            },
            "textDocument/rename" => return self.rename(params, file),
            _ => Value::Null,
        };
        Ok(result)
    }

    /// Translate the completion query using the captured project view.
    fn completion(
        &self,
        params: &Value,
        file: FileId,
        positions: &PositionIndex<'_>,
    ) -> QueryResult {
        let view = &self.project.view;
        let Some((_, byte)) = self.at(params) else {
            return Ok(json!([]));
        };
        let started = Instant::now();
        let candidates = Arc::new(
            folio_ide::completion(view, file, byte, &|| view.is_cancelled()).map_err(
                |cancelled| {
                    tracing::debug!(?cancelled, "completion query cancelled");
                    (-32800, "completion cancelled".into())
                },
            )?,
        );
        let candidates_us = started.elapsed().as_micros();
        let response_started = Instant::now();
        let completion_id = self
            .completions
            .insert(self.generation, Arc::clone(&candidates));
        let mut items = Vec::with_capacity(candidates.len());
        let mut cached_range: Option<(TextRange, Option<folio_ide::Range>)> = None;
        for (index, item) in candidates.iter().enumerate() {
            if index % 128 == 0 && view.is_cancelled() {
                return Err((-32800, "completion cancelled".into()));
            }
            // Most candidates share one edit range; avoid rescanning its UTF-16 line.
            if cached_range
                .as_ref()
                .is_none_or(|(range, _)| *range != item.replacement)
            {
                cached_range = Some((
                    item.replacement,
                    positions.range(item.replacement, self.encoding),
                ));
            }
            let Some(range) = cached_range.as_ref().and_then(|(_, range)| *range) else {
                continue;
            };
            items.push(json!({"label":item.label,"detail":item.detail,"kind":item.kind,
                        "textEdit":{"range":range_json(range),"newText":item.insert_text},
                        "data":{"project":self.project_id,"generation":self.generation,"completion":completion_id,"index":index}}));
        }
        tracing::debug!(
            ?file,
            count = items.len(),
            candidates_us,
            response_us = response_started.elapsed().as_micros(),
            "collected completion candidates"
        );
        let mut result = json!({"isIncomplete":false});
        result["items"] = Value::Array(items);
        Ok(result)
    }

    /// Translate the inlay hints query using the captured project view.
    fn inlay_hints(
        &self,
        params: &Value,
        file: FileId,
        positions: &PositionIndex<'_>,
    ) -> QueryResult {
        let view = &self.project.view;
        if !self.settings.parameter_names {
            return Ok(json!([]));
        }
        let Some(range) = crate::protocol::parse_range(&params["range"]) else {
            return Err((-32602, "invalid inlay hint range".into()));
        };
        let Some(start) = positions.offset(range.start, self.encoding) else {
            return Err((-32602, "invalid range start".into()));
        };
        let Some(end) = positions.offset(range.end, self.encoding) else {
            return Err((-32602, "invalid range end".into()));
        };
        if start > end {
            return Err((-32602, "reversed inlay hint range".into()));
        }
        Ok(json!(
            folio_ide::inlay_hints(view, file, TextRange { start, end })
                .iter()
                .filter_map(|hint| {
                    let position = positions.position(hint.byte, self.encoding)?;
                    let mut label = json!({"value":hint.label});
                    if let Some(symbol) = &hint.parameter
                        && let Some(location) = self.declaration_location(symbol)
                    {
                        label["location"] = location;
                    }
                    Some(
                        json!({"position":{"line":position.line,"character":position.character},
                        "label":[label],"kind":2,"paddingRight":true}),
                    )
                })
                .collect::<Vec<_>>()
        ))
    }

    /// Translate the rename query using the captured project view.
    fn rename(&self, params: &Value, file: FileId) -> QueryResult {
        let view = &self.project.view;
        let Some((_, byte)) = self.at(params) else {
            return Err((-32602, "no editable symbol at position".into()));
        };
        let name = params["newName"]
            .as_str()
            .ok_or((-32602, "missing new name".into()))?;
        let edits = folio_ide::rename(view, file, byte, name)
            .map_err(|error| (-32602, error.to_string()))?;
        let mut grouped = BTreeMap::<FileId, Vec<Value>>::new();
        for edit in edits {
            let range = view
                .positions(edit.span.file)
                .and_then(|positions| positions.range(edit.span.range, self.encoding))
                .ok_or_else(|| (-32602, String::from("invalid rename range")))?;
            grouped
                .entry(edit.span.file)
                .or_default()
                .push(json!({"range":range_json(range),"newText":edit.replacement}));
        }
        let mut documents = Vec::with_capacity(grouped.len());
        for (file, edits) in grouped {
            let uri = self
                .opened
                .uri(&view.sources[&file].canonical_path)
                .ok_or_else(|| {
                    (
                        -32801,
                        String::from("rename target URI belongs to another open document"),
                    )
                })?;
            documents.push(json!({
                "textDocument":{"uri":uri,"version":self.versions.get(&file)},
                "edits":edits
            }));
        }
        Ok(json!({"documentChanges":documents}))
    }

    fn resolve_completion(&self, params: &Value) -> QueryResult {
        let data = &params["data"];
        if data["project"].as_str() != Some(&self.project_id)
            || data["generation"].as_u64() != Some(self.generation)
        {
            return Err((-32801, "completion snapshot changed".into()));
        }
        let item = data["completion"]
            .as_u64()
            .zip(data["index"].as_u64())
            .and_then(|(id, index)| {
                self.completions
                    .get(id, self.generation, usize::try_from(index).ok()?)
            })
            .filter(|item| params["label"].as_str() == Some(item.label.as_str()))
            .ok_or((-32801, "completion candidate expired".into()))?;
        let mut result = params.clone();
        if item.symbol.is_some()
            && let Some(hover) = folio_ide::completion_hover(&self.project.view, &item)
        {
            result["detail"] = json!(hover.declaration);
            let origin = hover
                .owner_script
                .as_deref()
                .and_then(|owner| requests::symbol_origin(self.project.resolved.metadata(), owner));
            result["documentation"] = json!({"kind":if self.markdown{"markdown"}else{"plaintext"},
                "value":presentation::hover_text(&hover,origin.as_deref(),&self.settings,self.markdown,&[],self.project.resolved.context().dialect)});
        } else if self.settings.hover.documentation
            && let Some(documentation) = &item.documentation
        {
            result["documentation"] = json!({"kind":"plaintext","value":documentation});
        }
        Ok(result)
    }

    fn lenses(&self, file: FileId, uri: &str, positions: &PositionIndex<'_>) -> Value {
        if !self.settings.lenses.enabled || !self.commands {
            return json!([]);
        }
        let view = &self.project.view;
        let Some(script) = view.analysis.hir(file) else {
            return json!([]);
        };
        // Member facts already carry their name spans and dispatch kind.
        // Resolving each span back into a symbol would index every expression.
        let root = script.name.iter().map(|name| (name.span, true, true));
        let members = script
            .members
            .iter()
            .filter(|member| {
                matches!(
                    member.symbol,
                    Symbol::Member { .. } | Symbol::StateMember { .. }
                )
            })
            .map(|member| {
                (
                    member.span,
                    false,
                    matches!(
                        member.kind,
                        folio_hir::MemberKind::Function { global: false, .. }
                    ),
                )
            });
        let mut lenses = Vec::new();
        for (span, is_script, hierarchy_target) in root.chain(members) {
            if view.is_cancelled() {
                return json!([]);
            }
            let Some(range) = positions.range(span.range, self.encoding) else {
                continue;
            };
            for (enabled, kind) in [
                (self.settings.lenses.kinds.references, "references"),
                (
                    self.settings.lenses.kinds.implementations && hierarchy_target,
                    "implementations",
                ),
                (self.settings.lenses.kinds.source && is_script, "source"),
                (
                    self.settings.lenses.kinds.implementations
                        && is_script
                        && script.parent.is_some(),
                    "parent",
                ),
            ] {
                if enabled {
                    lenses.push(json!({"range":range_json(range),"data":{"uri":uri,
                        "position":{"line":range.start.line,"character":range.start.character},
                        "project":self.project_id,"generation":self.generation,"kind":kind}}));
                }
            }
        }
        Value::Array(lenses)
    }

    fn resolve_lens(&self, params: &Value) -> QueryResult {
        let data = &params["data"];
        if data["project"].as_str() != Some(&self.project_id)
            || data["generation"].as_u64() != Some(self.generation)
        {
            return Err((-32801, "CodeLens snapshot changed".into()));
        }
        let query = json!({"textDocument":{"uri":data["uri"]},"position":data["position"]});
        let symbol = self
            .occurrence(&query)
            .ok_or((-32801, "CodeLens symbol changed".into()))?;
        let view = &self.project.view;
        let mut lens = params.clone();
        let command = match data["kind"].as_str() {
            Some("parent") => {
                let (file, _) = self
                    .at(&query)
                    .ok_or((-32602, "invalid parent lens".into()))?;
                let parent = view
                    .analysis
                    .hir(file)
                    .and_then(|script| script.parent.clone())
                    .ok_or((-32801, "parent declaration changed".into()))?;
                let location = self
                    .declaration_location(&Symbol::Script(parent.text.clone()))
                    .ok_or((-32602, "parent declaration unavailable".into()))?;
                json!({"title":format!("extends {}",parent.text),"command":"folio.openLocation","arguments":[location["uri"],location["range"]]})
            },
            Some("source") => {
                let owner = folio_ide::symbol_script(&symbol)
                    .ok_or((-32602, "invalid source lens".into()))?;
                let title = requests::symbol_origin(self.project.resolved.metadata(), owner)
                    .unwrap_or_else(|| owner.to_owned());
                let location = self
                    .declaration_location(&symbol)
                    .ok_or((-32602, "source unavailable".into()))?;
                json!({"title":title,"command":"folio.openLocation","arguments":[location["uri"],location["range"]]})
            },
            Some(kind @ ("references" | "implementations")) => {
                let count = if kind == "references" {
                    folio_ide::references_of(view, &symbol, false).len()
                } else {
                    folio_ide::implementation_symbols(view, &symbol).len()
                };
                let title = if kind == "references" {
                    format!("{count} project references")
                } else if matches!(symbol, Symbol::Script(_)) {
                    format!("{count} derived scripts")
                } else {
                    format!("{count} overrides")
                };
                json!({"title":title,"command":if kind=="references"{"folio.showReferences"}else{"folio.showImplementations"},
                    "arguments":[data["uri"],data["position"],self.project_id,self.generation]})
            },
            _ => return Err((-32602, "invalid CodeLens kind".into())),
        };
        lens["command"] = command;
        Ok(lens)
    }
}
