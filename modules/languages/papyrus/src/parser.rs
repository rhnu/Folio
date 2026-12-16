use folio_source::TextRange;
use rowan::{GreenNodeBuilder, Language};

use crate::{LexToken, PapyrusDialect, Parse, SyntaxError, SyntaxErrorKind, SyntaxKind, lex};

/// Parses the supported Papyrus subset and retains all source text on errors.
pub fn parse(source: &str, dialect: PapyrusDialect) -> Parse {
    let mut parser = Parser {
        source,
        dialect,
        tokens: lex(source, dialect),
        cursor: 0,
        control_depth: 0,
        builder: GreenNodeBuilder::new(),
        errors: Vec::new(),
    };
    for token in &parser.tokens {
        let message = match token.kind {
            SyntaxKind::UnclosedString => Some("unclosed string"),
            SyntaxKind::UnclosedComment => Some("unclosed comment"),
            _ => None,
        };
        if let Some(message) = message {
            parser.errors.push(SyntaxError {
                kind: if token.kind == SyntaxKind::UnclosedString {
                    SyntaxErrorKind::UnclosedString
                } else {
                    SyntaxErrorKind::UnclosedComment
                },
                range: token.range,
                message: message.to_owned(),
            });
        }
    }
    parser
        .builder
        .start_node(crate::PapyrusLanguage::kind_to_raw(SyntaxKind::Root));
    while !parser.done() {
        parser.eat_blank();
        if parser.done() {
            break;
        }
        if parser.at_keyword("scriptname") {
            parser.script();
        } else if parser.at_keyword("import") {
            parser.import();
        } else if parser.starts_state() {
            parser.state();
        } else if parser.at_keyword("event") {
            parser.event();
        } else if parser.starts_property() {
            parser.property();
        } else if parser.starts_function() {
            parser.function();
        } else if parser.at_keyword("return") {
            parser.error_line(
                SyntaxErrorKind::ReturnOutsideFunction,
                "return outside function",
            );
        } else if parser.starts_variable() {
            parser.variable();
        } else {
            parser.error_line(
                SyntaxErrorKind::ExpectedDeclaration,
                "expected script or function declaration",
            );
        }
    }
    parser.builder.finish_node();
    let green = parser.builder.finish();
    debug_assert_eq!(green.text_len(), rowan::TextSize::of(source));
    crate::source_structure::validate(
        &crate::SyntaxNode::new_root(green.clone()),
        source,
        &mut parser.errors,
    );
    tracing::debug!(
        bytes = source.len(),
        errors = parser.errors.len(),
        "parsed Papyrus source"
    );
    Parse {
        dialect,
        green,
        errors: parser.errors,
    }
}

mod expressions;
mod statements;

/// Limit the depth carried into recursive CST, semantic and lowering visitors.
/// This is a compiler resource bound, independent of Papyrus VM table sizes.
const MAX_NESTING: usize = 128;

struct Parser<'a> {
    source: &'a str,
    dialect: PapyrusDialect,
    tokens: Vec<LexToken>,
    cursor: usize,
    control_depth: usize,
    builder: GreenNodeBuilder<'static>,
    errors: Vec<SyntaxError>,
}

impl Parser<'_> {
    fn done(&self) -> bool { self.cursor >= self.tokens.len() }

    fn significant(&self) -> Option<usize> {
        (self.cursor..self.tokens.len()).find(|&index| !self.inline_trivia(index))
    }

    fn inline_trivia(&self, index: usize) -> bool {
        let token = self.tokens[index];
        token.kind.is_trivia() && !token.ends_line(self.source)
    }

    fn newline_like(&self, index: usize) -> bool { self.tokens[index].ends_line(self.source) }

    fn current(&self) -> Option<LexToken> { self.significant().map(|index| self.tokens[index]) }

    fn kind(&self) -> Option<SyntaxKind> { self.current().map(|token| token.kind) }

    fn text(&self) -> Option<&str> { self.current().map(|token| token.text(self.source)) }

    fn keyword(&self, token: LexToken, keyword: &str) -> bool {
        token.is_keyword && token.text(self.source).eq_ignore_ascii_case(keyword)
    }

    fn at_keyword(&self, keyword: &str) -> bool {
        self.current()
            .is_some_and(|token| self.keyword(token, keyword))
    }

    fn line_tokens(&self) -> impl Iterator<Item = LexToken> + '_ {
        self.tokens[self.cursor..]
            .iter()
            .copied()
            .take_while(|token| !token.ends_line(self.source))
            .filter(|token| !token.kind.is_trivia())
    }

    /// Look ahead only through the optional array suffix, never across a
    /// statement boundary or through an entire function header or initializer.
    fn after_type(&self) -> Option<LexToken> {
        let mut words = self.line_tokens();
        if words.next()?.kind != SyntaxKind::Ident {
            return None;
        }
        let next = words.next()?;
        if next.kind == SyntaxKind::LBracket {
            if words.next()?.kind != SyntaxKind::RBracket {
                return None;
            }
            words.next()
        } else {
            Some(next)
        }
    }

    fn starts_function(&self) -> bool {
        self.at_keyword("function")
            || self
                .after_type()
                .is_some_and(|token| self.keyword(token, "function"))
    }

    fn starts_variable(&self) -> bool {
        !self.is_unsupported_statement()
            && self
                .after_type()
                .is_some_and(|token| token.kind == SyntaxKind::Ident)
    }

    fn starts_state(&self) -> bool {
        self.at_keyword("state")
            || (self.at_keyword("auto")
                && self
                    .line_tokens()
                    .nth(1)
                    .is_some_and(|token| self.keyword(token, "state")))
    }

    fn starts_property(&self) -> bool {
        self.after_type()
            .is_some_and(|token| self.keyword(token, "property"))
    }

    fn is_unsupported_statement(&self) -> bool {
        self.current()
            .filter(|token| token.is_keyword)
            .is_some_and(|token| {
                [
                    "if",
                    "elseif",
                    "else",
                    "endif",
                    "while",
                    "endwhile",
                    "event",
                    "endevent",
                    "state",
                    "endstate",
                    "property",
                    "endproperty",
                    "auto",
                    "autoreadonly",
                    "import",
                ]
                .iter()
                .any(|keyword| token.text(self.source).eq_ignore_ascii_case(keyword))
            })
    }

    fn start(&mut self, kind: SyntaxKind) {
        self.builder
            .start_node(crate::PapyrusLanguage::kind_to_raw(kind));
    }

    fn finish(&mut self) { self.builder.finish_node(); }

    fn bump(&mut self) {
        let token = self.tokens[self.cursor];
        self.builder.token(
            crate::PapyrusLanguage::kind_to_raw(token.kind),
            token.text(self.source),
        );
        self.cursor += 1;
    }

    fn trivia(&mut self) {
        while !self.done() && self.inline_trivia(self.cursor) {
            self.bump();
        }
    }

    fn eat_blank(&mut self) {
        loop {
            self.trivia();
            if self
                .significant()
                .is_some_and(|index| self.newline_like(index))
            {
                self.trivia();
                self.bump();
            } else {
                break;
            }
        }
    }

    fn bump_kind(&mut self, kind: SyntaxKind) -> bool {
        if self.kind() == Some(kind) {
            self.trivia();
            self.bump();
            true
        } else {
            false
        }
    }

    fn bump_keyword(&mut self, keyword: &str) -> bool {
        if self.at_keyword(keyword) {
            self.trivia();
            self.bump();
            true
        } else {
            false
        }
    }

    fn issue(&mut self, kind: SyntaxErrorKind, message: &str) {
        let range = self.significant().map_or(
            TextRange {
                start: self.source.len(),
                end: self.source.len(),
            },
            |index| self.tokens[index].range,
        );
        self.errors.push(SyntaxError {
            kind,
            range,
            message: message.to_owned(),
        });
    }

    fn issue_missing(&mut self, kind: SyntaxErrorKind, message: &str) {
        let offset = self
            .significant()
            .map_or(self.source.len(), |index| self.tokens[index].range.start);
        self.errors.push(SyntaxError {
            kind,
            range: TextRange {
                start: offset,
                end: offset,
            },
            message: message.to_owned(),
        });
        self.builder
            .token(crate::PapyrusLanguage::kind_to_raw(SyntaxKind::Missing), "");
    }

    fn expect_kind(&mut self, kind: SyntaxKind, message: &str) {
        if !self.bump_kind(kind) {
            self.issue_missing(SyntaxErrorKind::Missing(kind), message);
        }
    }

    fn name(&mut self, message: &str) {
        if self.current().is_some_and(|token| token.is_keyword) {
            self.issue(
                SyntaxErrorKind::UnexpectedText,
                "reserved word cannot be a declaration name",
            );
        }
        self.expect_kind(SyntaxKind::Ident, message);
    }

    fn type_name(&mut self, message: &str) {
        if self.current().is_some_and(|token| {
            token.is_keyword && !self.dialect.is_primitive(token.text(self.source))
        }) {
            self.issue(
                SyntaxErrorKind::UnexpectedText,
                "reserved word cannot be a type name",
            );
        }
        self.expect_kind(SyntaxKind::Ident, message);
    }

    fn script(&mut self) {
        self.start(SyntaxKind::ScriptDecl);
        self.bump_keyword("scriptname");
        self.name("expected script name");
        if self.bump_keyword("extends") {
            self.name("expected parent script name");
        }
        self.flags();
        self.line_tail();
        self.finish();
    }

    fn import(&mut self) {
        self.start(SyntaxKind::ImportDecl);
        self.bump_keyword("import");
        self.name("expected imported script name");
        self.line_tail();
        self.finish();
    }

    /// Declaration flags are parsed as words and validated against the project's flag set later.
    fn flags(&mut self) -> bool {
        let mut native = false;
        while !self.at_line_end() && self.kind() == Some(SyntaxKind::Ident) {
            native |= self.at_keyword("native");
            self.trivia();
            self.bump();
        }
        native
    }

    fn state(&mut self) {
        self.start(SyntaxKind::StateDecl);
        self.bump_keyword("auto");
        self.bump_keyword("state");
        self.name("expected state name");
        self.flags();
        self.line_tail();
        self.start(SyntaxKind::Block);
        loop {
            self.eat_blank();
            if self.done() || self.at_keyword("scriptname") || self.starts_state() {
                self.issue_missing(SyntaxErrorKind::MissingEndState, "expected EndState");
                break;
            }
            if self.bump_keyword("endstate") {
                self.line_tail();
                break;
            }
            if self.at_keyword("event") {
                self.event();
            } else if self.starts_function() {
                self.function();
            } else {
                self.error_line(
                    SyntaxErrorKind::ExpectedDeclaration,
                    "expected state member",
                );
            }
        }
        self.finish();
        self.finish();
    }

    fn property(&mut self) {
        self.start(SyntaxKind::PropertyDecl);
        self.type_ref();
        self.bump_keyword("property");
        self.name("expected property name");
        if self.bump_kind(SyntaxKind::Equals) {
            self.expression();
        }
        let automatic = self.at_keyword("auto") || self.at_keyword("autoreadonly");
        self.flags();
        self.line_tail();
        if !automatic {
            self.start(SyntaxKind::Block);
            loop {
                self.eat_blank();
                if self.done()
                    || self.at_keyword("scriptname")
                    || self.starts_state()
                    || self.starts_property()
                    || self.at_keyword("event")
                {
                    self.issue_missing(SyntaxErrorKind::MissingEndProperty, "expected EndProperty");
                    break;
                }
                if self.bump_keyword("endproperty") {
                    self.line_tail();
                    break;
                }
                if self.starts_function() {
                    self.function();
                } else {
                    self.error_line(
                        SyntaxErrorKind::ExpectedDeclaration,
                        "expected property accessor",
                    );
                }
            }
            self.finish();
        }
        self.finish();
    }

    fn event(&mut self) {
        self.start(SyntaxKind::EventDecl);
        self.bump_keyword("event");
        self.name("expected event name");
        self.parameters();
        let native = self.flags();
        self.line_tail();
        if !native {
            self.body("endevent", SyntaxErrorKind::MissingEndEvent);
        }
        self.finish();
    }

    fn function(&mut self) {
        self.start(SyntaxKind::FunctionDecl);
        if !self.at_keyword("function") {
            self.type_ref();
        }
        if !self.bump_keyword("function") {
            self.issue_missing(
                SyntaxErrorKind::MissingFunctionKeyword,
                "expected Function keyword",
            );
        }
        self.name("expected function name");
        self.parameters();
        let native = self.flags();
        self.line_tail();
        if native {
            self.finish();
            return;
        }
        self.body("endfunction", SyntaxErrorKind::MissingEndFunction);
        self.finish();
    }

    fn body(&mut self, closing: &str, missing: SyntaxErrorKind) {
        self.start(SyntaxKind::Block);
        loop {
            self.eat_blank();
            if self.done() {
                self.issue_missing(missing, &format!("expected {closing}"));
                break;
            }
            if self.at_keyword(closing) {
                self.bump_keyword(closing);
                self.line_tail();
                break;
            }
            // A declaration at line start is a recovery boundary for a missing EndFunction.
            if self.at_keyword("scriptname")
                || self.starts_function()
                || self.at_keyword("event")
                || self.starts_property()
                || self.starts_state()
                || self.at_keyword("endstate")
                || self.at_keyword("endproperty")
                || (closing != "endfunction" && self.at_keyword("endfunction"))
                || (closing != "endevent" && self.at_keyword("endevent"))
            {
                self.issue_missing(
                    missing,
                    &format!("expected {closing} before next declaration"),
                );
                break;
            }
            self.statement();
        }
        self.finish();
    }

    fn type_ref(&mut self) {
        self.start(SyntaxKind::TypeRef);
        self.type_name("expected type");
        if self.bump_kind(SyntaxKind::LBracket) {
            self.expect_kind(SyntaxKind::RBracket, "expected ]");
        }
        self.finish();
    }

    fn variable(&mut self) {
        self.start(SyntaxKind::VariableDecl);
        self.type_ref();
        self.name("expected variable name");
        if self.bump_kind(SyntaxKind::Equals) {
            self.expression();
        }
        self.flags();
        self.line_tail();
        self.finish();
    }

    fn parameters(&mut self) {
        self.start(SyntaxKind::ParameterList);
        if !self.bump_kind(SyntaxKind::LParen) {
            self.issue_missing(SyntaxErrorKind::Missing(SyntaxKind::LParen), "expected (");
            self.finish();
            return;
        }
        while !self.done()
            && self.kind() != Some(SyntaxKind::RParen)
            && self.kind() != Some(SyntaxKind::Newline)
        {
            let before = self.cursor;
            self.start(SyntaxKind::Parameter);
            self.type_ref();
            self.name("expected parameter name");
            if self.bump_kind(SyntaxKind::Equals) {
                self.expression();
            }
            self.finish();
            if self.cursor == before {
                break;
            }
            if !self.bump_kind(SyntaxKind::Comma) {
                break;
            }
            if self.kind() == Some(SyntaxKind::RParen) {
                self.issue_missing(
                    SyntaxErrorKind::Missing(SyntaxKind::Ident),
                    "expected parameter after comma",
                );
                break;
            }
        }
        self.expect_kind(SyntaxKind::RParen, "expected )");
        self.finish();
    }

    fn at_line_end(&self) -> bool {
        self.significant()
            .is_none_or(|index| self.newline_like(index))
    }

    fn line_tail(&mut self) {
        self.trivia();
        if !self.at_line_end() {
            self.issue(SyntaxErrorKind::UnexpectedText, "unexpected text on line");
            self.start(SyntaxKind::Error);
            while !self.done() && !self.at_line_end() {
                self.bump();
            }
            self.finish();
        }
        if self.at_line_end() && !self.done() {
            self.bump();
        }
    }

    fn nesting_error(&mut self) {
        self.issue(
            SyntaxErrorKind::NestingLimit,
            &format!("Folio supports up to {MAX_NESTING} nested control and expression levels"),
        );
    }

    fn error_line(&mut self, kind: SyntaxErrorKind, message: &str) {
        self.issue(kind, message);
        self.start(SyntaxKind::Error);
        while !self.done() && !self.at_line_end() {
            self.bump();
        }
        if !self.done() {
            self.bump();
        }
        self.finish();
    }
}

#[cfg(test)]
mod tests;
