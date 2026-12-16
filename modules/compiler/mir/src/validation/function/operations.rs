//! Check legalized primitive, comparison and array operations.

use super::{Access, Kind, SlotId, Type, Value, Verifier, expect_type};
use crate::{BinaryOp, Op, UnaryOp};

impl Verifier<'_, '_> {
    pub(super) fn operation(&mut self, op: &Op) {
        match op {
            Op::Assign(dest, value) => self.assign(*dest, value),
            Op::Cast(dest, value) => self.cast(*dest, value),
            Op::Unary {
                operator,
                dest,
                value,
            } => {
                let ty = match operator {
                    UnaryOp::NegInt => Type::Int,
                    UnaryOp::NegFloat => Type::Float,
                    UnaryOp::Not => Type::Bool,
                };
                self.destination(*dest, &ty);
                self.require(value, &ty, "unary operand");
            },
            Op::Binary {
                operator,
                dest,
                left,
                right,
            } => self.binary(*operator, *dest, left, right),
            Op::CallMethod {
                name,
                receiver,
                dest,
                args,
            } => self.method(name, receiver, *dest, args),
            Op::CallStatic {
                script,
                name,
                dest,
                args,
            } => self.global(script, name, *dest, args),
            Op::CallParent { name, dest, args } => self.parent(name, *dest, args),
            Op::PropertyGet {
                name,
                dest,
                receiver,
            } => self.get(name, receiver, *dest),
            Op::PropertySet {
                name,
                value,
                receiver,
            } => self.set(name, receiver, value),
            Op::ArrayCreate { dest, length } => self.create(*dest, length),
            Op::ArrayLength { dest, array } => {
                self.destination(*dest, &Type::Int);
                let array = self.value(array);
                self.element(array.as_deref());
            },
            Op::ArrayGet { dest, array, index } => {
                let ty = self.slot(*dest, Access::Write);
                self.require(index, &Type::Int, "array index");
                let array = self.value(array);
                if let (Some(element), Some(ty)) = (self.element(array.as_deref()), ty) {
                    expect_type(self.errors, self.at, "array read", element, &ty);
                }
            },
            Op::ArraySet {
                array,
                index,
                value,
            } => {
                self.require(index, &Type::Int, "array index");
                self.array_item(array, value);
            },
            Op::ArrayFind {
                dest,
                array,
                value,
                start,
                ..
            } => {
                self.destination(*dest, &Type::Int);
                self.require(start, &Type::Int, "array search start");
                self.array_item(array, value);
            },
        }
    }

    fn assign(&mut self, dest: SlotId, value: &Value) {
        let ty = self.slot(dest, Access::Write);
        let actual = self.value(value);
        if let (Some(ty), Some(actual)) = (ty, actual) {
            expect_type(self.errors, self.at, "assignment", &actual, &ty);
        }
    }

    fn cast(&mut self, dest: SlotId, value: &Value) {
        let ty = self.slot(dest, Access::Write);
        let actual = self.value(value);
        if let (Some(ty), Some(actual)) = (ty, actual)
            && !castable(&actual, &ty)
        {
            self.issue(Kind::TypeMismatch {
                role: "cast",
                expected: ty.into_owned(),
                actual: actual.into_owned(),
            });
        }
    }

    fn create(&mut self, dest: SlotId, length: &Value) {
        let ty = self.slot(dest, Access::Write);
        self.element(ty.as_deref());
        self.value(length);
        let limit = self.script.target.max_array_length;
        if !matches!(length, Value::Int(n) if u32::try_from(*n).is_ok_and(|n| (1..=limit).contains(&n)))
        {
            self.issue(Kind::InvalidArrayLength { limit });
        }
    }

    fn binary(&mut self, operator: BinaryOp, dest: SlotId, left: &Value, right: &Value) {
        use BinaryOp::{
            AddFloat, AddInt, AddString, DivFloat, DivInt, Eq, Gt, Gte, Lt, Lte, ModInt, MulFloat,
            MulInt, SubFloat, SubInt,
        };
        let ty = match operator {
            AddInt | SubInt | MulInt | DivInt | ModInt => Type::Int,
            AddFloat | SubFloat | MulFloat | DivFloat => Type::Float,
            AddString => Type::String,
            Eq | Lt | Lte | Gt | Gte => {
                self.destination(dest, &Type::Bool);
                let left = self.value(left);
                let right = self.value(right);
                if let (Some(left), Some(right)) = (left, right) {
                    if operator != Eq && !matches!(*left, Type::Int | Type::Float) {
                        self.issue(Kind::InvalidType {
                            role: "ordered comparison",
                            actual: left.into_owned(),
                        });
                    } else if operator == Eq && *left == Type::None {
                        expect_type(self.errors, self.at, "equality", &left, &right);
                    } else {
                        expect_type(self.errors, self.at, "comparison", &right, &left);
                    }
                }
                return;
            },
        };
        self.destination(dest, &ty);
        self.require(left, &ty, "left operand");
        self.require(right, &ty, "right operand");
    }

    fn element<'a>(&mut self, ty: Option<&'a Type>) -> Option<&'a Type> {
        let ty = ty?;
        if let Type::Array(item) = ty {
            Some(item)
        } else {
            self.issue(Kind::InvalidType {
                role: "array operand",
                actual: ty.clone(),
            });
            None
        }
    }

    fn array_item(&mut self, array: &Value, item: &Value) {
        let ty = self.value(array);
        let element = self.element(ty.as_deref());
        let actual = self.value(item);
        if let (Some(element), Some(actual)) = (element, actual) {
            expect_type(self.errors, self.at, "array element", &actual, element);
        }
    }
}

fn castable(from: &Type, to: &Type) -> bool {
    match to {
        Type::None => false,
        Type::Bool => true,
        Type::String => !matches!(from, Type::None),
        Type::Int | Type::Float => {
            matches!(from, Type::Bool | Type::Int | Type::Float | Type::String)
        },
        Type::Object(_) => matches!(from, Type::Object(_) | Type::None),
        Type::Array(_) => matches!(from, Type::None) || from.same_type(to),
    }
}
