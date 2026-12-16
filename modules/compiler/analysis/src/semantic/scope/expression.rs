//! Expression facts, type checks, and implicit conversions.
use folio_hir::{Argument, UnaryOperator};

use super::{
    Access, BinaryOperator, Binding, ExprId, ExpressionFact, ExpressionKind, MemberNamespace,
    NameRef, Place, Scope, SourceSpan, Symbol, SyntaxKind, SyntaxNode, Type, assignable, castable,
    direct_expression, direct_expressions, implicitly_convertible, is_expression, key, known_type,
    span, token_span, type_text,
};

/// Type, resolved binding, and typed expression shape before fact publication.
type ExpressionParts = (Type, Option<Binding>, ExpressionKind);

impl Scope<'_> {
    pub(super) fn expr(&mut self, node: &SyntaxNode) -> ExprId {
        self.expr_with_access(node, Access::Read)
    }

    /// Assignment destinations may omit Get; their receiver/index expressions still read values.
    pub(super) fn expr_with_access(&mut self, node: &SyntaxNode, access: Access) -> ExprId {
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
        let Some((ty, binding, mut kind)) = parts else {
            return self.error_expr(location);
        };
        if matches!(
            kind,
            ExpressionKind::Reference(_) | ExpressionKind::Member { .. }
        ) {
            let receiver = match kind {
                ExpressionKind::Member { owner, .. } => Some(owner),
                _ => None,
            };
            if let Some(binding) = &binding {
                if let Some(place) = self.bound_place(binding, receiver, access) {
                    kind = ExpressionKind::Place(place);
                }
            } else if let ExpressionKind::Member { owner, name } = &kind
                && matches!(self.nodes[*owner].ty, Type::Array(_))
                && ty == Type::Int
                && name.text.eq_ignore_ascii_case("length")
            {
                kind = ExpressionKind::ArrayLength {
                    array: *owner,
                    name: name.clone(),
                };
            }
        }
        self.nodes.push_expr(ExpressionFact {
            span: location,
            ty,
            binding,
            conversion: None,
            kind,
        })
    }

    /// Select a place and check accessor permissions exactly where a source name is bound.
    fn bound_place(
        &mut self,
        binding: &Binding,
        receiver: Option<ExprId>,
        access: Access,
    ) -> Option<Place> {
        let at = binding.name.span;
        match &binding.symbol {
            Symbol::Parameter { .. } | Symbol::Local { .. } => Some(Place::Frame),
            Symbol::Member {
                namespace: MemberNamespace::Variable,
                ..
            } => Some(Place::Field),
            Symbol::Member {
                namespace: MemberNamespace::Property,
                script,
                name,
            } => {
                let property = self
                    .world
                    .scripts
                    .get(&key(script))?
                    .members
                    .properties
                    .get(&key(name))?;
                if matches!(access, Access::Read | Access::Update | Access::Receiver)
                    && !property.property.readable()
                {
                    self.issue(
                        "semantic.write-only-property",
                        "property has no readable accessor",
                        at,
                    );
                }
                if matches!(access, Access::Write | Access::Update) && property.property.read_only()
                {
                    self.issue(
                        "semantic.read-only-property",
                        "property has no writable accessor",
                        at,
                    );
                }
                if receiver.is_none() && property.property.auto() && script == &self.script.name {
                    Some(Place::AutoProperty {
                        read_only: property.property.read_only(),
                    })
                } else {
                    Some(Place::Property { receiver })
                }
            },
            Symbol::Intrinsic { .. }
            | Symbol::StateMember { .. }
            | Symbol::Member {
                namespace: MemberNamespace::Callable,
                ..
            } if matches!(access, Access::Read | Access::Receiver) => {
                self.issue(
                    "semantic.function-value",
                    "a callable must be invoked with parentheses",
                    at,
                );
                None
            },
            Symbol::Script(_)
                if access == Access::Read && !binding.name.text.eq_ignore_ascii_case("self") =>
            {
                self.issue(
                    "semantic.type-as-value",
                    "a script name cannot be used as a value",
                    at,
                );
                None
            },
            _ => None,
        }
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
                if !legal || self.script.parent.is_none() || self.global {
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
                self.nodes[inner].ty.clone(),
                self.nodes[inner].binding.clone(),
                ExpressionKind::Parenthesized(inner),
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
        let token = node
            .children_with_tokens()
            .filter_map(rowan::NodeOrToken::into_token)
            .find(|token| !token.kind().is_trivia())?;
        let operator = match token.kind() {
            SyntaxKind::Bang => UnaryOperator::Not,
            SyntaxKind::Plus => UnaryOperator::Positive,
            SyntaxKind::Minus => UnaryOperator::Negative,
            _ => return None,
        };
        let operand = self.expr(&direct_expression(node)?);
        let ty = match (&self.nodes[operand].ty, operator) {
            (Type::Error, _) => Type::Error,
            (ty, UnaryOperator::Not) if implicitly_convertible(self.world, ty, &Type::Bool) => {
                self.expect(operand, &Type::Bool, "semantic.operator-type");
                Type::Bool
            },
            (ty @ (Type::Int | Type::Float), UnaryOperator::Positive | UnaryOperator::Negative) => {
                ty.clone()
            },
            _ => {
                self.issue(
                    "semantic.operator-type",
                    format!("invalid operand for {}", token.text()),
                    location,
                );
                Type::Error
            },
        };
        Some((ty, None, ExpressionKind::Unary { operator, operand }))
    }

    fn binary_expression(
        &mut self,
        node: &SyntaxNode,
        location: SourceSpan,
    ) -> Option<ExpressionParts> {
        let mut children = direct_expressions(node);
        let left = self.expr(&children.next()?);
        let token = node
            .children_with_tokens()
            .filter_map(rowan::NodeOrToken::into_token)
            .find(|token| !token.kind().is_trivia())?;
        if token.text().eq_ignore_ascii_case("as") {
            let right = node
                .children()
                .find(|child| child.kind() == SyntaxKind::TypeRef)?;
            let target = Type::from_spelling(&type_text(&right), self.script.dialect);
            let ty = if !known_type(self.world, &target) {
                self.issue(
                    "semantic.unknown-type",
                    format!("unknown cast type {target:?}"),
                    span(self.file, &right),
                );
                Type::Error
            } else if !castable(self.world, &self.nodes[left].ty, &target) {
                self.issue(
                    "semantic.invalid-cast",
                    format!("cannot cast {:?} to {target:?}", self.nodes[left].ty),
                    location,
                );
                Type::Error
            } else {
                target.clone()
            };
            return Some((
                ty,
                None,
                ExpressionKind::Cast {
                    value: left,
                    target,
                },
            ));
        }
        let right = self.expr(&children.next()?);
        let operator = match token.kind() {
            SyntaxKind::Plus => BinaryOperator::Add,
            SyntaxKind::Minus => BinaryOperator::Subtract,
            SyntaxKind::Star => BinaryOperator::Multiply,
            SyntaxKind::Slash => BinaryOperator::Divide,
            SyntaxKind::Percent => BinaryOperator::Remainder,
            SyntaxKind::EqEq => BinaryOperator::Equal,
            SyntaxKind::NotEq => BinaryOperator::NotEqual,
            SyntaxKind::Less => BinaryOperator::Less,
            SyntaxKind::LessEq => BinaryOperator::LessEqual,
            SyntaxKind::Greater => BinaryOperator::Greater,
            SyntaxKind::GreaterEq => BinaryOperator::GreaterEqual,
            SyntaxKind::AndAnd => BinaryOperator::And,
            SyntaxKind::OrOr => BinaryOperator::Or,
            _ => return None,
        };
        let operator = operator.at(token_span(self.file, &token));
        let ty = self.binary_type(operator.kind, left, right, operator.span);
        Some((
            ty,
            None,
            ExpressionKind::Binary {
                operator,
                left,
                right,
            },
        ))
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
            let (ty, binding) = self.resolve_member(owner, &name, access);
            (ty, binding, ExpressionKind::Member { owner, name })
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
            let index = self.expr(&index_node);
            self.expect(index, &Type::Int, "semantic.index-type");
            let ty = match &self.nodes[owner].ty {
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
                ExpressionKind::Place(Place::Element {
                    array: owner,
                    index,
                }),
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
            let length = self.expr(&length_node);
            self.expect(length, &Type::Int, "semantic.array-size-type");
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
                    length,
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
        let callee = self.expr_with_access(&direct_expression(node)?, Access::Callee);
        let mut arguments = Vec::new();
        for child in node
            .children()
            .filter(|child| {
                is_expression(child.kind()) || child.kind() == SyntaxKind::NamedArgument
            })
            .skip(1)
        {
            let (label, value) = if child.kind() == SyntaxKind::NamedArgument {
                let mut parts = direct_expressions(&child);
                let label = parts.next().map(|part| NameRef {
                    text: part.text().to_string(),
                    span: span(self.file, &part),
                });
                let value = if let Some(part) = parts.next() {
                    self.expr(&part)
                } else {
                    self.error_expr(span(self.file, &child))
                };
                (label, value)
            } else {
                (None, self.expr(&child))
            };
            arguments.push(Argument {
                value,
                label,
                parameter: None,
            });
        }
        let (ty, target, parameter_defaults) =
            match self.check_call(callee, &mut arguments, location) {
                Some(call) => (
                    self.nodes[callee].ty.clone(),
                    Some(call.target),
                    call.defaults,
                ),
                None => (Type::Error, None, Vec::new()),
            };
        Some((
            ty,
            None,
            ExpressionKind::Call {
                callee,
                target,
                arguments,
                parameter_defaults,
            },
        ))
    }

    fn error_expr(&mut self, span: SourceSpan) -> ExprId {
        let fact = ExpressionFact {
            span,
            ty: Type::Error,
            binding: None,
            conversion: None,
            kind: ExpressionKind::Missing,
        };
        self.nodes.push_expr(fact)
    }

    /// Both ordinary and compound operators use the same promotion rules.
    pub(super) fn binary_type(
        &mut self,
        operator: BinaryOperator,
        left: ExprId,
        right: ExprId,
        location: SourceSpan,
    ) -> Type {
        use BinaryOperator::{
            Add, And, Divide, Equal, Greater, GreaterEqual, Less, LessEqual, Multiply, NotEqual,
            Or, Remainder, Subtract,
        };
        let lhs = &self.nodes[left].ty;
        let rhs = &self.nodes[right].ty;
        if matches!(lhs, Type::Error) || matches!(rhs, Type::Error) {
            return Type::Error;
        }
        let numeric =
            matches!(lhs, Type::Int | Type::Float) && matches!(rhs, Type::Int | Type::Float);
        let wider = if lhs == &Type::Float || rhs == &Type::Float {
            Type::Float
        } else {
            Type::Int
        };
        let (ty, coerce) = match operator {
            Add if (lhs == &Type::String
                && matches!(rhs, Type::String | Type::Int | Type::Float))
                || (rhs == &Type::String && matches!(lhs, Type::Int | Type::Float)) =>
            {
                (Type::String, Some(Type::String))
            },
            Add | Subtract | Multiply | Divide | Remainder if numeric => {
                (wider.clone(), Some(wider))
            },
            Less | LessEqual | Greater | GreaterEqual if numeric => (Type::Bool, Some(wider)),
            Equal | NotEqual
                if assignable(self.world, lhs, rhs) || assignable(self.world, rhs, lhs) =>
            {
                (Type::Bool, numeric.then_some(wider))
            },
            And | Or
                if implicitly_convertible(self.world, lhs, &Type::Bool)
                    && implicitly_convertible(self.world, rhs, &Type::Bool) =>
            {
                (Type::Bool, Some(Type::Bool))
            },
            _ => {
                self.issue(
                    "semantic.operator-type",
                    format!("invalid operands {lhs:?} and {rhs:?} for {operator:?}"),
                    location,
                );
                return Type::Error;
            },
        };
        if let Some(expected) = coerce {
            for id in [left, right] {
                self.expect(id, &expected, "semantic.operator-type");
            }
        }
        ty
    }
}
