//! Statement boundaries and control-flow bodies retain the shared lossless parser state.
use rowan::Language;

use super::{MAX_NESTING, Parser, SyntaxErrorKind, SyntaxKind};

impl Parser<'_> {
    pub(super) fn statement(&mut self) {
        self.start(SyntaxKind::Statement);
        if self.at_keyword("if") || self.at_keyword("while") {
            if self.control_depth == MAX_NESTING {
                self.skip_control_statement();
            } else {
                self.control_depth += 1;
                if self.at_keyword("if") {
                    self.if_statement();
                } else {
                    self.while_statement();
                }
                self.control_depth -= 1;
            }
            self.finish();
            return;
        }
        if self.is_unsupported_statement() {
            self.error_line(
                SyntaxErrorKind::UnsupportedStatement,
                "unsupported statement",
            );
            self.finish();
            return;
        }
        if self.at_keyword("return") {
            self.start(SyntaxKind::ReturnStmt);
            self.bump_keyword("return");
            if !self.at_line_end() {
                self.expression();
            }
            self.finish();
        } else if self.starts_variable() {
            self.variable();
            self.finish();
            return;
        } else if !self.at_line_end() {
            let checkpoint = self.builder.checkpoint();
            self.expression();
            if matches!(
                self.kind(),
                Some(
                    SyntaxKind::Equals
                        | SyntaxKind::PlusEq
                        | SyntaxKind::MinusEq
                        | SyntaxKind::StarEq
                        | SyntaxKind::SlashEq
                        | SyntaxKind::PercentEq
                )
            ) {
                self.builder.start_node_at(
                    checkpoint,
                    crate::PapyrusLanguage::kind_to_raw(SyntaxKind::AssignmentStmt),
                );
                self.trivia();
                self.bump();
                self.expression();
                self.finish();
            }
        }
        self.line_tail();
        self.finish();
    }

    fn if_statement(&mut self) {
        self.start(SyntaxKind::IfStmt);
        self.bump_keyword("if");
        self.expression();
        self.line_tail();
        self.control_block();
        while self.at_keyword("elseif") {
            self.start(SyntaxKind::ElseIfClause);
            self.bump_keyword("elseif");
            self.expression();
            self.line_tail();
            self.control_block();
            self.finish();
        }
        if self.at_keyword("else") {
            self.start(SyntaxKind::ElseClause);
            self.bump_keyword("else");
            self.line_tail();
            self.control_block();
            self.finish();
        }
        if self.bump_keyword("endif") {
            self.line_tail();
        } else {
            self.issue_missing(SyntaxErrorKind::MissingEndIf, "expected EndIf");
        }
        self.finish();
    }

    fn while_statement(&mut self) {
        self.start(SyntaxKind::WhileStmt);
        self.bump_keyword("while");
        self.expression();
        self.line_tail();
        self.control_block();
        if self.bump_keyword("endwhile") {
            self.line_tail();
        } else {
            self.issue_missing(SyntaxErrorKind::MissingEndWhile, "expected EndWhile");
        }
        self.finish();
    }

    fn ends_body(&self) -> bool {
        self.done()
            || [
                "endfunction",
                "endevent",
                "endstate",
                "endproperty",
                "scriptname",
                "event",
            ]
            .iter()
            .any(|word| self.at_keyword(word))
            || self.starts_function()
            || self.starts_state()
            || self.starts_property()
    }

    /// Leave enclosing terminators and new declarations for their owning parser frame.
    fn control_block(&mut self) {
        self.start(SyntaxKind::Block);
        loop {
            self.eat_blank();
            if self.ends_body()
                || ["else", "elseif", "endif", "endwhile"]
                    .iter()
                    .any(|word| self.at_keyword(word))
            {
                break;
            }
            self.statement();
        }
        self.finish();
    }

    /// Skip one whole over-nested statement without recursing into its body.
    fn skip_control_statement(&mut self) {
        self.nesting_error();
        self.start(SyntaxKind::Error);
        let mut depth = 0usize;
        loop {
            self.eat_blank();
            if self.ends_body() {
                break;
            }
            if self.at_keyword("if") || self.at_keyword("while") {
                depth += 1;
            } else if self.at_keyword("endif") || self.at_keyword("endwhile") {
                depth -= 1;
            }
            while !self.done() && !self.newline_like(self.cursor) {
                self.bump();
            }
            if depth == 0 {
                break;
            }
        }
        self.finish();
    }
}
