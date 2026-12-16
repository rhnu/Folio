//! Parameter binding and statement checking for one shared semantic scope.
use folio_hir::{BinaryOperator, Block, ExprId, MemberNamespace, Place};

use super::{
    BTreeSet, Binding, DeclarationFact, Diagnostic, ExpressionFact, ExpressionKind, Local,
    MemberKind, NameRef, ParameterDefault, Scope, Severity, SourceSpan, Statement, Symbol,
    SyntaxKind, SyntaxNode, Type, assignable, castable, diagnostic, direct_expression,
    direct_expressions, implicitly_convertible, is_expression, key, known_type,
    lookup_callable_member, lookup_member, lookup_state_member, missing_argument_literal, span,
    state_runtime_intrinsic_type, token_span, type_text,
};

mod call;
mod expression;
mod resolution;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Access {
    Read,
    Write,
    Update,
    Receiver,
    Callee,
}

impl Scope<'_> {
    fn issue(&mut self, code: &str, message: impl Into<String>, at: SourceSpan) {
        self.diagnostics.push(diagnostic(code, message, at));
    }

    pub(super) fn collect_parameters(&mut self) {
        for parameter in &self.member.parameters {
            let name = &parameter.name;
            let definition = parameter.span;
            let symbol = Symbol::Parameter {
                owner: Box::new(self.member.symbol.clone()),
                name: name.clone(),
            };
            let local = Local {
                ty: parameter.ty.clone(),
                symbol: symbol.clone(),
                definition,
            };
            if !self.bind_local(name, local) {
                self.issue(
                    "semantic.duplicate-parameter",
                    format!("duplicate parameter {name}"),
                    definition,
                );
            }
            self.declarations.push(DeclarationFact {
                symbol,
                ty: parameter.ty.clone(),
                span: definition,
            });
        }
    }

    fn bind_local(&mut self, name: &str, local: Local) -> bool {
        let std::collections::btree_map::Entry::Vacant(entry) = self.locals.entry(key(name)) else {
            return false;
        };
        self.declared.push(entry.key().clone());
        entry.insert(local);
        true
    }

    pub(super) fn block(&mut self, block: &SyntaxNode) -> Block {
        let mark = self.declared.len();
        let mut statements = Vec::new();
        for node in block
            .children()
            .filter(|node| node.kind() == SyntaxKind::Statement)
        {
            if self.interrupted || (self.cancelled)() {
                self.interrupted = true;
                break;
            }
            if let Some(statement) = self.statement(&node) {
                statements.push(self.nodes.push_stmt(statement));
            }
        }
        for name in self.declared.drain(mark..) {
            self.locals.remove(&name);
        }
        statements
    }

    fn statement(&mut self, wrapper: &SyntaxNode) -> Option<Statement> {
        let node = wrapper.children().next()?;
        match node.kind() {
            SyntaxKind::ReturnStmt => {
                let value = direct_expression(&node).map(|expr| self.expr(&expr));
                if let Some(value) = value {
                    self.expect(value, &self.member.ty, "semantic.return-type");
                } else if self.member.ty != Type::Void {
                    self.issue(
                        "semantic.missing-return-value",
                        "return value required",
                        span(self.file, &node),
                    );
                }
                Some(Statement::Return {
                    span: span(self.file, &node),
                    value,
                })
            },
            SyntaxKind::VariableDecl => self.local_variable(&node),
            SyntaxKind::AssignmentStmt => Some(self.assignment_statement(&node)),
            SyntaxKind::IfStmt => self.conditional_statement(&node),
            SyntaxKind::WhileStmt => {
                let condition = direct_expression(&node).map(|expr| self.expr(&expr))?;
                self.expect(condition, &Type::Bool, "semantic.condition-type");
                let body = node
                    .children()
                    .find(|child| child.kind() == SyntaxKind::Block)
                    .map_or_default(|block| self.block(&block));
                Some(Statement::While {
                    span: span(self.file, &node),
                    condition,
                    body,
                })
            },
            kind if is_expression(kind) => Some(Statement::Expression(self.expr(&node))),
            _ => Some(Statement::Error(span(self.file, &node))),
        }
    }

    /// Analyze the assignment statement with the current lexical scope.
    fn assignment_statement(&mut self, node: &SyntaxNode) -> Statement {
        let expressions = direct_expressions(node).collect::<Vec<_>>();
        if expressions.len() < 2 {
            return Statement::Error(span(self.file, node));
        }
        let compound = node
            .children_with_tokens()
            .filter_map(rowan::NodeOrToken::into_token)
            .find_map(|token| {
                let operator = match token.kind() {
                    SyntaxKind::PlusEq => BinaryOperator::Add,
                    SyntaxKind::MinusEq => BinaryOperator::Subtract,
                    SyntaxKind::StarEq => BinaryOperator::Multiply,
                    SyntaxKind::SlashEq => BinaryOperator::Divide,
                    SyntaxKind::PercentEq => BinaryOperator::Remainder,
                    _ => return None,
                };
                Some(operator.at(token_span(self.file, &token)))
            });
        let access = if compound.is_some() {
            Access::Update
        } else {
            Access::Write
        };
        let target = self.expr_with_access(&expressions[0], access);
        let value = self.expr(&expressions[1]);
        let at = span(self.file, node);
        let target_ty = self.nodes[target].ty.clone();
        if target_ty == Type::Error {
            return Statement::Error(at);
        }
        if !matches!(self.nodes[target].kind, ExpressionKind::Place(_)) {
            self.issue(
                "semantic.not-assignable",
                "assignment target is not writable",
                self.nodes[target].span,
            );
            return Statement::Error(at);
        }
        if let Some(operator) = compound {
            let result = self.binary_type(operator.kind, target, value, operator.span);
            if !assignable(self.world, &result, &target_ty) {
                self.issue(
                    "semantic.assignment-type",
                    format!("compound result {result:?} cannot be assigned to {target_ty:?}"),
                    at,
                );
            }
        } else {
            self.expect(value, &target_ty, "semantic.assignment-type");
        }
        Statement::Assignment {
            span: at,
            target,
            value,
            compound,
        }
    }

    /// Analyze the conditional statement with the current lexical scope.
    fn conditional_statement(&mut self, node: &SyntaxNode) -> Option<Statement> {
        let condition = direct_expression(node).map(|expr| self.expr(&expr))?;
        self.expect(condition, &Type::Bool, "semantic.condition-type");
        let then_branch = node
            .children()
            .find(|child| child.kind() == SyntaxKind::Block)
            .map_or_default(|block| self.block(&block));
        let mut else_if = Vec::new();
        let mut else_branch = Vec::new();
        for clause in node.children().filter(|child| {
            matches!(
                child.kind(),
                SyntaxKind::ElseIfClause | SyntaxKind::ElseClause
            )
        }) {
            if clause.kind() == SyntaxKind::ElseIfClause
                && let Some(expr) = direct_expression(&clause)
            {
                let test = self.expr(&expr);
                self.expect(test, &Type::Bool, "semantic.condition-type");
                let branch = clause
                    .children()
                    .find(|child| child.kind() == SyntaxKind::Block)
                    .map_or_default(|block| self.block(&block));
                else_if.push((test, branch));
                continue;
            }
            if let Some(block) = clause
                .children()
                .find(|child| child.kind() == SyntaxKind::Block)
            {
                else_branch.extend(self.block(&block));
            }
        }
        Some(Statement::If {
            span: span(self.file, node),
            condition,
            then_branch,
            else_if,
            else_branch,
        })
    }

    fn local_variable(&mut self, node: &SyntaxNode) -> Option<Statement> {
        let ty = node
            .children()
            .find(|child| child.kind() == SyntaxKind::TypeRef)
            .map_or(Type::Error, |node| {
                Type::from_spelling(&type_text(&node), self.script.dialect)
            });
        let token = node
            .children_with_tokens()
            .filter_map(rowan::NodeOrToken::into_token)
            .find(|token| token.kind() == SyntaxKind::Ident)?;
        let name = token.text().to_string();
        let definition = token_span(self.file, &token);
        if !known_type(self.world, &ty) {
            self.issue(
                "semantic.unknown-type",
                format!("unknown type {ty:?}"),
                definition,
            );
        }
        let symbol = Symbol::Local {
            owner: Box::new(self.member.symbol.clone()),
            name: name.clone(),
            identity: definition.range.start,
        };
        let declaration = DeclarationFact {
            symbol: symbol.clone(),
            ty: ty.clone(),
            span: definition,
        };
        if self
            .script
            .members
            .get(&key(&name))
            .is_some_and(|member| member.kind == MemberKind::Variable)
        {
            self.issue(
                "semantic.local-member-conflict",
                format!("local {name} conflicts with a script variable"),
                definition,
            );
        }
        if !self.bind_local(
            &name,
            Local {
                ty: ty.clone(),
                symbol,
                definition,
            },
        ) {
            self.issue(
                "semantic.duplicate-local",
                format!("duplicate local {name}"),
                definition,
            );
        }
        self.declarations.push(declaration.clone());
        let value = direct_expression(node).map(|expr| self.expr(&expr));
        if let Some(value) = value {
            self.expect(value, &ty, "semantic.initializer-type");
        }
        Some(Statement::Variable { declaration, value })
    }

    fn expect(&mut self, id: ExprId, expected: &Type, code: &str) {
        let value = &mut self.nodes[id];
        if !implicitly_convertible(self.world, &value.ty, expected) {
            let at = value.span;
            let actual = value.ty.clone();
            self.issue(code, format!("expected {expected:?}, found {actual:?}"), at);
        } else if value.ty != Type::Error && !value.ty.same_type(expected) {
            value.conversion = Some(expected.clone());
        }
    }
}
