//! Expression facts, type checks, and implicit conversions.
use super::{
    Access, Binding, CallFact, CheckedCall, ExpressionFact, ExpressionKind, MemberKind, NameRef,
    Scope, SourceSpan, Symbol, SyntaxKind, SyntaxNode, Type, assignable, castable,
    direct_expression, direct_expressions, implicitly_convertible, is_expression, known_type,
    lookup_callable_member, lookup_member, lookup_state_member, span, token_span, type_text,
};

/// Type, resolved binding, and typed expression shape before fact publication.
type ExpressionParts = (Type, Option<Binding>, ExpressionKind);

impl Scope<'_> {
    pub(super) fn expr(&mut self, node: &SyntaxNode) -> ExpressionFact {
        self.expr_with_access(node, Access::Read)
    }

    /// Assignment destinations may omit Get; their receiver/index expressions still read values.
    pub(super) fn expr_with_access(&mut self, node: &SyntaxNode, access: Access) -> ExpressionFact {
        let location = span(self.file, node);
        let parts = match node.kind() {
            SyntaxKind::LiteralExpr => Some(Self::literal_expression(node)),
            SyntaxKind::NameExpr => self.name_expression(node, location, access),
            SyntaxKind::ParenExpr => self.parenthesized_expression(node, location),
            SyntaxKind::UnaryExpr => self.unary_expression(node, location),
            SyntaxKind::BinaryExpr => self.binary_expression(node, location),
            SyntaxKind::MemberExpr => self.member_expression(node, access),
            SyntaxKind::IndexExpr => self.index_expression(node, location),
            SyntaxKind::NewArrayExpr => self.new_array_expression(node, location),
            SyntaxKind::CallExpr => self.call_expression(node, location),
            _ => None,
        };
        let Some((ty, binding, kind)) = parts else {
            return self.error_expr(location);
        };
        let fact = ExpressionFact {
            span: location,
            ty,
            binding,
            conversion: None,
            kind,
        };
        if matches!(access, Access::Read | Access::Receiver)
            && matches!(
                fact.kind,
                ExpressionKind::Reference(_) | ExpressionKind::Member { .. }
            )
        {
            self.check_readable(&fact);
            if access == Access::Read && fact.is_script_qualifier() {
                self.issue(
                    "semantic.type-as-value",
                    "a script name cannot be used as a value",
                    fact.span,
                );
            }
        }
        self.result.script.expressions.push(fact.clone());
        fact
    }

    /// Analyze the literal expression and retain its bindings and conversions.
    fn literal_expression(node: &SyntaxNode) -> ExpressionParts {
        {
            let literal = node.text().to_string();
            let ty = match literal.to_ascii_lowercase().as_str() {
                "true" | "false" => Type::Bool,
                "none" => Type::None,
                _ if literal.starts_with('"') => Type::String,
                _ if literal.contains('.') => Type::Float,
                _ => Type::Int,
            };
            (ty, None, ExpressionKind::Literal(literal))
        }
    }

    /// Analyze the name expression and retain its bindings and conversions.
    fn name_expression(
        &mut self,
        node: &SyntaxNode,
        location: SourceSpan,
        access: Access,
    ) -> Option<ExpressionParts> {
        let parts = {
            let token = node
                .children_with_tokens()
                .find_map(rowan::NodeOrToken::into_token)?;
            let name = NameRef {
                text: token.text().to_string(),
                span: token_span(self.file, &token),
            };
            if name.text.eq_ignore_ascii_case("parent") {
                let legal = node
                    .parent()
                    .filter(|parent| parent.kind() == SyntaxKind::MemberExpr)
                    .and_then(|member| {
                        member
                            .parent()
                            .filter(|parent| parent.kind() == SyntaxKind::CallExpr)
                            .map(|call| (member, call))
                    })
                    .is_some_and(|(member, call)| {
                        direct_expression(&call).as_ref() == Some(&member)
                    });
                if !legal || self.script.parent.is_none() || self.member.global {
                    self.issue(
                        "semantic.parent-context",
                        "Parent requires an inherited instance function call",
                        location,
                    );
                    return None;
                }
            }
            let (ty, binding) = self.resolve_name(&name, access);
            (ty, binding, ExpressionKind::Reference(name))
        };
        Some(parts)
    }

    /// Analyze the paren expression and retain its bindings and conversions.
    fn parenthesized_expression(
        &mut self,
        node: &SyntaxNode,
        _location: SourceSpan,
    ) -> Option<ExpressionParts> {
        let parts = {
            let child = direct_expression(node)?;
            let inner = self.expr(&child);
            (
                inner.ty.clone(),
                inner.binding.clone(),
                ExpressionKind::Parenthesized(Box::new(inner)),
            )
        };
        Some(parts)
    }

    /// Analyze the unary expression and retain its bindings and conversions.
    fn unary_expression(
        &mut self,
        node: &SyntaxNode,
        location: SourceSpan,
    ) -> Option<ExpressionParts> {
        let parts = {
            let operator = node
                .children_with_tokens()
                .find_map(rowan::NodeOrToken::into_token)
                .map_or_default(|token| token.text().to_string());
            let child = direct_expression(node)?;
            let mut operand = self.expr(&child);
            let ty = match operator.as_str() {
                "!" if operand.ty != Type::Error
                    && implicitly_convertible(self.world, &operand.ty, &Type::Bool) =>
                {
                    if operand.ty != Type::Bool && operand.ty != Type::Error {
                        operand.conversion = Some(Type::Bool);
                    }
                    Type::Bool
                },
                "+" | "-" if matches!(operand.ty, Type::Int | Type::Float) => operand.ty.clone(),
                _ if operand.ty == Type::Error => Type::Error,
                _ => {
                    self.issue(
                        "semantic.operator-type",
                        format!("invalid operand for {operator}"),
                        location,
                    );
                    Type::Error
                },
            };
            (
                ty,
                None,
                ExpressionKind::Unary {
                    operator,
                    operand: Box::new(operand),
                },
            )
        };
        Some(parts)
    }

    /// Analyze the binary expression and retain its bindings and conversions.
    fn binary_expression(
        &mut self,
        node: &SyntaxNode,
        location: SourceSpan,
    ) -> Option<ExpressionParts> {
        let parts = {
            let mut children = direct_expressions(node);
            let left = children.next()?;
            let mut left = self.expr(&left);
            let operator = node
                .children_with_tokens()
                .filter_map(rowan::NodeOrToken::into_token)
                .find(|token| !token.kind().is_trivia())
                .map_or_default(|token| token.text().to_string());
            if operator.eq_ignore_ascii_case("as") {
                let right = node
                    .children()
                    .find(|child| child.kind() == SyntaxKind::TypeRef)?;
                let target = Type::from_spelling(&type_text(&right), self.script.dialect);
                if !known_type(self.world, &target) {
                    self.issue(
                        "semantic.unknown-type",
                        format!("unknown cast type {target:?}"),
                        span(self.file, &right),
                    );
                }
                let allowed = castable(self.world, &left.ty, &target);
                if !allowed {
                    self.issue(
                        "semantic.invalid-cast",
                        format!("cannot cast {:?} to {target:?}", left.ty),
                        location,
                    );
                }
                (
                    if allowed { target.clone() } else { Type::Error },
                    None,
                    ExpressionKind::Cast {
                        value: Box::new(left),
                        target,
                    },
                )
            } else {
                let right = children.next()?;
                let mut right = self.expr(&right);
                if matches!(operator.as_str(), "&&" | "||") {
                    for operand in [&mut left, &mut right] {
                        if implicitly_convertible(self.world, &operand.ty, &Type::Bool)
                            && operand.ty != Type::Bool
                            && operand.ty != Type::Error
                        {
                            operand.conversion = Some(Type::Bool);
                        }
                    }
                }
                let left_type = left.conversion.as_ref().unwrap_or(&left.ty);
                let right_type = right.conversion.as_ref().unwrap_or(&right.ty);
                let ty = self.binary_type(&operator, left_type, right_type, location);
                if operator == "+" && ty == Type::String {
                    for operand in [&mut left, &mut right] {
                        if matches!(operand.ty, Type::Int | Type::Float) {
                            operand.conversion = Some(Type::String);
                        }
                    }
                }
                (
                    ty,
                    None,
                    ExpressionKind::Binary {
                        operator,
                        left: Box::new(left),
                        right: Box::new(right),
                    },
                )
            }
        };
        Some(parts)
    }

    /// Analyze the member expression and retain its bindings and conversions.
    fn member_expression(&mut self, node: &SyntaxNode, access: Access) -> Option<ExpressionParts> {
        let parts = {
            let owner_node = direct_expression(node)?;
            let owner = self.expr_with_access(&owner_node, Access::Receiver);
            let token = node
                .children_with_tokens()
                .filter_map(rowan::NodeOrToken::into_token)
                .find(|token| token.kind() == SyntaxKind::Ident)?;
            let name = NameRef {
                text: token.text().to_string(),
                span: token_span(self.file, &token),
            };
            let (ty, binding) = self.resolve_member(&owner, &name, access);
            (
                ty,
                binding,
                ExpressionKind::Member {
                    owner: Box::new(owner),
                    name,
                },
            )
        };
        Some(parts)
    }

    /// Analyze the index expression and retain its bindings and conversions.
    fn index_expression(
        &mut self,
        node: &SyntaxNode,
        location: SourceSpan,
    ) -> Option<ExpressionParts> {
        let parts = {
            let mut children = direct_expressions(node);
            let owner_node = children.next()?;
            let index_node = children.next()?;
            let owner = self.expr(&owner_node);
            let mut index = self.expr(&index_node);
            self.expect(&mut index, &Type::Int, "semantic.index-type");
            let ty = match &owner.ty {
                Type::Array(element) => *element.clone(),
                Type::Error => Type::Error,
                _ => {
                    self.issue(
                        "semantic.not-array",
                        "index target is not an array",
                        location,
                    );
                    Type::Error
                },
            };
            (
                ty,
                None,
                ExpressionKind::Index {
                    owner: Box::new(owner),
                    index: Box::new(index),
                },
            )
        };
        Some(parts)
    }

    /// Analyze the newarray expression and retain its bindings and conversions.
    fn new_array_expression(
        &mut self,
        node: &SyntaxNode,
        location: SourceSpan,
    ) -> Option<ExpressionParts> {
        let parts = {
            let element_type = node
                .children_with_tokens()
                .filter_map(rowan::NodeOrToken::into_token)
                .filter(|token| token.kind() == SyntaxKind::Ident)
                .nth(1)
                .map_or(Type::Error, |token| {
                    Type::from_spelling(token.text(), self.script.dialect)
                });
            let length_node = direct_expression(node)?;
            let mut length = self.expr(&length_node);
            self.expect(&mut length, &Type::Int, "semantic.array-size-type");
            if !known_type(self.world, &element_type) {
                self.issue(
                    "semantic.unknown-type",
                    format!("unknown type {element_type:?}"),
                    location,
                );
            }
            (
                Type::Array(Box::new(element_type.clone())),
                None,
                ExpressionKind::NewArray {
                    element_type,
                    length: Box::new(length),
                },
            )
        };
        Some(parts)
    }

    /// Analyze the call expression and retain its bindings and conversions.
    fn call_expression(
        &mut self,
        node: &SyntaxNode,
        location: SourceSpan,
    ) -> Option<ExpressionParts> {
        let parts = {
            let mut children = direct_expressions(node);
            let callee_node = children.next()?;
            let callee = self.expr_with_access(&callee_node, Access::Callee);
            let mut names = Vec::new();
            let mut arguments = Vec::new();
            for child in node
                .children()
                .filter(|child| {
                    is_expression(child.kind()) || child.kind() == SyntaxKind::NamedArgument
                })
                .skip(1)
            {
                if child.kind() == SyntaxKind::NamedArgument {
                    let mut parts = child.children().filter(|part| is_expression(part.kind()));
                    let name = parts.next().map(|part| part.text().to_string());
                    let value = if let Some(part) = parts.next() {
                        self.expr(&part)
                    } else {
                        self.error_expr(span(self.file, &child))
                    };
                    names.push(name);
                    arguments.push(value);
                } else {
                    names.push(None);
                    arguments.push(self.expr(&child));
                }
            }
            let CheckedCall {
                result: ty,
                target,
                ordinals: bound,
                defaults,
            } = self.check_call(&callee, &mut arguments, &names, location);
            let is_global = target
                .as_ref()
                .and_then(|symbol| match symbol {
                    Symbol::Member { script, name } => {
                        lookup_callable_member(self.world, script, name).map(|(_, member)| member)
                    },
                    Symbol::StateMember {
                        script,
                        state,
                        name,
                    } => lookup_state_member(self.world, script, state, name)
                        .map(|(_, member)| member),
                    _ => None,
                })
                .is_some_and(|member| member.global);
            self.result.script.calls.push(CallFact {
                span: location,
                target,
                arguments: bound.clone(),
                result: ty.clone(),
            });
            (
                ty,
                None,
                ExpressionKind::Call {
                    callee: Box::new(callee),
                    arguments,
                    argument_ordinals: bound,
                    parameter_defaults: defaults,
                    is_global,
                },
            )
        };
        Some(parts)
    }

    pub(super) fn check_readable(&mut self, fact: &ExpressionFact) {
        let Some(binding) = &fact.binding else { return };
        let callable = match &binding.symbol {
            Symbol::Member { script, name } => {
                let Some((_, member)) = lookup_member(self.world, script, name) else {
                    return;
                };
                if member.kind == MemberKind::Property && !member.readable {
                    self.issue(
                        "semantic.write-only-property",
                        "property has no readable accessor",
                        fact.span,
                    );
                }
                matches!(
                    member.kind,
                    MemberKind::Function | MemberKind::Event | MemberKind::UnknownCallable
                )
            },
            Symbol::Intrinsic { .. } | Symbol::StateMember { .. } => true,
            _ => false,
        };
        if callable {
            self.issue(
                "semantic.function-value",
                "a callable must be invoked with parentheses",
                fact.span,
            );
        }
    }

    fn error_expr(&mut self, span: SourceSpan) -> ExpressionFact {
        let fact = ExpressionFact {
            span,
            ty: Type::Error,
            binding: None,
            conversion: None,
            kind: ExpressionKind::Missing,
        };
        self.result.script.expressions.push(fact.clone());
        fact
    }

    pub(super) fn binary_type(
        &mut self,
        operator: &str,
        left: &Type,
        right: &Type,
        location: SourceSpan,
    ) -> Type {
        if matches!(left, Type::Error) || matches!(right, Type::Error) {
            return Type::Error;
        }
        let numeric =
            matches!(left, Type::Int | Type::Float) && matches!(right, Type::Int | Type::Float);
        match operator {
            "+" if (left == &Type::String
                && matches!(right, Type::String | Type::Int | Type::Float))
                || (right == &Type::String && matches!(left, Type::Int | Type::Float)) =>
            {
                Type::String
            },
            "+" | "-" | "*" | "/" | "%" if numeric => {
                if left == &Type::Float || right == &Type::Float {
                    Type::Float
                } else {
                    Type::Int
                }
            },
            "<" | ">" | "<=" | ">=" if numeric => Type::Bool,
            "==" | "!="
                if assignable(self.world, left, right) || assignable(self.world, right, left) =>
            {
                Type::Bool
            },
            "&&" | "||" if left == &Type::Bool && right == &Type::Bool => Type::Bool,
            _ => {
                self.issue(
                    "semantic.operator-type",
                    format!("invalid operands for {operator}"),
                    location,
                );
                Type::Error
            },
        }
    }
}
