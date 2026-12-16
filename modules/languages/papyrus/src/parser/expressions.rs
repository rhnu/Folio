use rowan::Language;

use super::{MAX_NESTING, Parser, SyntaxErrorKind, SyntaxKind};

impl Parser<'_> {
    pub(super) fn expression(&mut self) { self.subexpression(0, MAX_NESTING - self.control_depth); }

    /// Return the height of the parsed expression. Pratt parsing loops over
    /// left-associative and postfix chains, but their CST still grows deeper.
    fn subexpression(&mut self, min_power: u8, remaining: usize) -> usize {
        self.trivia();
        let checkpoint = self.builder.checkpoint();
        let Some(mut height) = self.expression_prefix(remaining) else {
            return 0;
        };
        while let Some((kind, power)) = self.extension(min_power) {
            if height >= remaining {
                self.skip_expression();
                break;
            }
            self.builder
                .start_node_at(checkpoint, crate::PapyrusLanguage::kind_to_raw(kind));
            self.trivia();
            let cast = self.at_keyword("as");
            self.bump();
            let child = match kind {
                SyntaxKind::MemberExpr => {
                    self.expect_kind(SyntaxKind::Ident, "expected member name");
                    0
                },
                SyntaxKind::IndexExpr => {
                    let index = self.subexpression(0, remaining - 1);
                    self.expect_kind(SyntaxKind::RBracket, "expected ]");
                    index
                },
                SyntaxKind::CallExpr => self.call_arguments(remaining - 1),
                _ if cast => {
                    self.type_ref();
                    0
                },
                _ => self.subexpression(power, remaining - 1),
            };
            height = height.max(child) + 1;
            self.finish();
        }
        height
    }

    fn extension(&self, min_power: u8) -> Option<(SyntaxKind, u8)> {
        use SyntaxKind::{BinaryExpr, CallExpr, IndexExpr, MemberExpr};
        let (kind, power) = match self.kind()? {
            SyntaxKind::Dot => (MemberExpr, 17),
            SyntaxKind::LBracket => (IndexExpr, 17),
            SyntaxKind::LParen => (CallExpr, 17),
            SyntaxKind::Star | SyntaxKind::Slash | SyntaxKind::Percent => (BinaryExpr, 11),
            SyntaxKind::Plus | SyntaxKind::Minus => (BinaryExpr, 9),
            SyntaxKind::Less
            | SyntaxKind::Greater
            | SyntaxKind::LessEq
            | SyntaxKind::GreaterEq
            | SyntaxKind::EqEq
            | SyntaxKind::NotEq => (BinaryExpr, 7),
            SyntaxKind::Ident if self.at_keyword("as") => (BinaryExpr, 15),
            SyntaxKind::AndAnd => (BinaryExpr, 3),
            SyntaxKind::OrOr => (BinaryExpr, 1),
            _ => return None,
        };
        (power >= min_power).then_some((kind, power + 1))
    }

    /// Keep the outer argument separator or closing delimiter for its caller.
    fn skip_expression(&mut self) {
        self.nesting_error();
        self.start(SyntaxKind::Error);
        let mut open = 0usize;
        while !self.done() && !self.newline_like(self.cursor) {
            match self.tokens[self.cursor].kind {
                SyntaxKind::RParen | SyntaxKind::RBracket | SyntaxKind::Comma if open == 0 => break,
                SyntaxKind::LParen | SyntaxKind::LBracket => open += 1,
                SyntaxKind::RParen | SyntaxKind::RBracket => open -= 1,
                _ => {},
            }
            self.bump();
        }
        self.finish();
    }

    fn call_arguments(&mut self, remaining: usize) -> usize {
        let mut height = 0;
        while !self.done() && self.kind() != Some(SyntaxKind::RParen) && !self.at_line_end() {
            let before = self.cursor;
            let argument = self.builder.checkpoint();
            let label = self.significant().filter(|&index| {
                let token = self.tokens[index];
                token.kind == SyntaxKind::Ident && !token.is_keyword
            });
            height = height.max(self.subexpression(0, remaining));
            if self.kind() == Some(SyntaxKind::Equals) {
                if label.is_none_or(|start| start + 1 != self.cursor) {
                    self.issue(
                        SyntaxErrorKind::UnexpectedText,
                        "expected a parameter name before =",
                    );
                }
                self.builder.start_node_at(
                    argument,
                    crate::PapyrusLanguage::kind_to_raw(SyntaxKind::NamedArgument),
                );
                self.bump_kind(SyntaxKind::Equals);
                height = height.max(self.subexpression(0, remaining));
                self.finish();
            }
            if self.cursor == before || !self.bump_kind(SyntaxKind::Comma) {
                break;
            }
            if self.kind() == Some(SyntaxKind::RParen) {
                self.issue_missing(
                    SyntaxErrorKind::ExpectedExpression,
                    "expected argument after comma",
                );
                break;
            }
        }
        self.expect_kind(SyntaxKind::RParen, "expected )");
        height
    }

    /// Parse the expression operand before postfix and binary binding.
    fn expression_prefix(&mut self, remaining: usize) -> Option<usize> {
        let kind = self.kind();
        if remaining == 0
            && (matches!(
                kind,
                Some(SyntaxKind::Plus | SyntaxKind::Minus | SyntaxKind::Bang | SyntaxKind::LParen)
            ) || self.at_keyword("new"))
        {
            self.skip_expression();
            return None;
        }
        let mut height = 0;
        match kind {
            Some(SyntaxKind::Plus | SyntaxKind::Minus | SyntaxKind::Bang) => {
                self.start(SyntaxKind::UnaryExpr);
                self.bump();
                height = 1 + self.subexpression(13, remaining - 1);
                self.finish();
            },
            Some(SyntaxKind::Ident) if self.at_keyword("new") => {
                self.start(SyntaxKind::NewArrayExpr);
                self.bump_keyword("new");
                self.type_name("expected array element type");
                self.expect_kind(SyntaxKind::LBracket, "expected [");
                height = 1 + self.subexpression(0, remaining - 1);
                self.expect_kind(SyntaxKind::RBracket, "expected ]");
                self.finish();
            },
            Some(SyntaxKind::Ident) => {
                let literal = self.text().is_some_and(|text| {
                    text.eq_ignore_ascii_case("true")
                        || text.eq_ignore_ascii_case("false")
                        || text.eq_ignore_ascii_case("none")
                });
                self.start(if literal {
                    SyntaxKind::LiteralExpr
                } else {
                    SyntaxKind::NameExpr
                });
                self.bump();
                self.finish();
            },
            Some(SyntaxKind::Number | SyntaxKind::String | SyntaxKind::UnclosedString) => {
                self.start(SyntaxKind::LiteralExpr);
                self.bump();
                self.finish();
            },
            Some(SyntaxKind::LParen) => {
                self.start(SyntaxKind::ParenExpr);
                self.bump();
                height = 1 + self.subexpression(0, remaining - 1);
                self.expect_kind(SyntaxKind::RParen, "expected )");
                self.finish();
            },
            _ => {
                self.issue_missing(SyntaxErrorKind::ExpectedExpression, "expected expression");
                return None;
            },
        }
        Some(height)
    }
}
