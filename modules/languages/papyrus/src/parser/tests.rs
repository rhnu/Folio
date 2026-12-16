use super::*;
use crate::SyntaxNode;

fn parsed(source: &str) -> Parse {
    let result = parse(source, PapyrusDialect::Skyrim);
    assert_eq!(result.syntax().text().to_string(), source);
    result
}

#[test]
fn accepts_commented_continuations_and_complete_native_headers() {
    for source in [
        "ScriptName Sample\nFunction Run()\nInt x = 3 + 4 \\ ; note\n + 5\nEndFunction\n",
        "ScriptName Sample\nEvent OnInit() One Two Three Four Five Six Seven Native\nFunction Run() Native\n",
        "ScriptName Sample\nEvent OnInit() One Two Three \\ ; note\nFour Five Six Seven Native\nFunction Run() Native\n",
        "ScriptName Sample\nInt \\ ; header note\nFunction Run() Native\nInt[] \\ ; property note\nProperty Values Auto\n",
    ] {
        let result = parsed(source);
        assert!(result.errors.is_empty(), "{:?}", result.errors);
    }
}

#[test]
fn nesting_recovery_preserves_text_and_the_next_declaration() {
    let deep = MAX_NESTING + 2;
    for expression in [
        format!("{}1{}", "(".repeat(deep), ")".repeat(deep)),
        format!("{}True", "!".repeat(deep)),
        format!("x{}", ".Field".repeat(deep)),
        format!("1{}", " + 1".repeat(deep)),
        format!("{}1{}", "F(".repeat(deep), ")".repeat(deep)),
        format!("data{}", "[0]".repeat(deep)),
        format!("x{}", " as Demo".repeat(deep)),
    ] {
        let source = format!(
            "ScriptName Demo\nFunction Run()\n F({expression}, 42)\nEndFunction\nFunction Next() Native\n"
        );
        let result = parsed(&source);
        let [issue] = result.errors.as_slice() else {
            panic!("unexpected diagnostics: {:?}", result.errors)
        };
        assert_eq!(issue.kind, SyntaxErrorKind::NestingLimit);
        assert!(issue.range.start < issue.range.end);
        let root = result.syntax();
        assert!(
            root.descendants()
                .any(|node| node.kind() == SyntaxKind::LiteralExpr
                    && node.text().to_string().trim() == "42")
        );
        assert_eq!(
            root.children()
                .filter(|node| node.kind() == SyntaxKind::FunctionDecl)
                .count(),
            2
        );
    }
}

#[test]
fn nested_controls_share_the_expression_limit_but_siblings_do_not() {
    let open = "If True\n".repeat(MAX_NESTING);
    let close = "EndIf\n".repeat(MAX_NESTING);
    for (statement, excessive) in [
        ("Return True", false),
        ("Return !True", true),
        ("While True\n If True\n Return\n EndIf\nEndWhile", true),
    ] {
        let source = format!(
            "ScriptName Demo\nFunction Run()\n{open}{statement}\n{close}EndFunction\nFunction Next() Native\n"
        );
        let result = parsed(&source);
        assert_eq!(
            result.errors.len(),
            usize::from(excessive),
            "{:?}",
            result.errors
        );
        if excessive {
            assert_eq!(result.errors[0].kind, SyntaxErrorKind::NestingLimit);
        }
        assert_eq!(
            result
                .syntax()
                .children()
                .filter(|node| node.kind() == SyntaxKind::FunctionDecl)
                .count(),
            2
        );
    }
    let arguments = "a, ".repeat(MAX_NESTING + 1);
    let expression = format!("F({arguments}a)");
    let source = format!("ScriptName Demo\nFunction Run()\n{expression}\nEndFunction\n");
    assert_eq!(parsed(&source).errors, []);
}

#[test]
fn rejects_reserved_names_in_every_declaration_position() {
    for body in [
        "ScriptName Length\n",
        "ScriptName Sample Extends Int\n",
        "ScriptName Sample\nImport While\n",
        "ScriptName Sample\nInt Length\n",
        "ScriptName Sample\nInt Property Parent Auto\n",
        "ScriptName Sample\nState True\nEndState\n",
        "ScriptName Sample\nFunction Return() Native\n",
        "ScriptName Sample\nEvent Self() Native\n",
        "ScriptName Sample\nFunction Run(Int as) Native\n",
        "ScriptName Sample\nFunction Run()\nInt lEnGtH\nEndFunction\n",
        "ScriptName Sample\nLength x\n",
    ] {
        assert!(!parsed(body).errors.is_empty(), "{body}");
    }
    let valid = parsed(
        "ScriptName Sample Hidden\nInt Conditional\nFunction Run(Int value)\nInt size = values.Length\nEndFunction\n",
    );
    assert!(valid.errors.is_empty(), "{:?}", valid.errors);
}

#[test]
fn rejects_missing_late_or_repeated_script_headers() {
    for source in [
        "Int x\n",
        "Int x\nScriptName Sample\n",
        "ScriptName Sample\nScriptName Other\n",
        "",
    ] {
        assert!(!parsed(source).errors.is_empty(), "{source}");
    }
    let result = parsed("; preamble\n;/ multiline\ncomment /;\nScriptName Sample\n");
    assert!(result.errors.is_empty(), "{:?}", result.errors);
}

#[test]
fn documentation_requires_an_eligible_header_on_the_previous_line() {
    for source in [
        "ScriptName Sample { inline }\n",
        "ScriptName Sample\n\n{ late }\n",
        "ScriptName Sample\nState Busy\n{ state }\nEndState\n",
        "ScriptName Sample\nInt x\n{ variable }\n",
        "ScriptName Sample\nFunction Run()\nInt x\n{ local }\nEndFunction\n",
        "ScriptName Sample\n{ docs } Int x\n",
        "ScriptName Sample\n{ docs }\n{ duplicate }\n",
    ] {
        assert!(!parsed(source).errors.is_empty(), "{source}");
    }
    let result = parsed(
        "ScriptName Sample\n{ script }\nInt Property Value Auto\n{ property }\nFunction Run()\n{ function\n  multiline }\nEndFunction\nEvent OnInit()\n{ event extension }\nEndEvent\nFunction NativeCall() Native\n{ native }\n",
    );
    assert!(result.errors.is_empty(), "{:?}", result.errors);
}

#[test]
fn cast_and_comparison_grouping_produces_reference_values() {
    for (expression, expected) in [
        ("1 As Float + 2.0", 3.0),
        ("1 \\ ; read the left side\r\n + 2", 3.0),
        ("1 \\ ;/ note /;\n As Float * 3.0", 3.0),
        ("-2 As Float + 3.0", 1.0),
        ("2 == 3 < 4", 1.0),
        ("1 + 2 * 3 As Float", 7.0),
    ] {
        let source =
            format!("ScriptName Sample\nFloat Function Run()\nReturn {expression}\nEndFunction\n");
        let result = parsed(&source);
        assert!(result.errors.is_empty(), "{:?}", result.errors);
        let value = result
            .syntax()
            .descendants()
            .find(|node| node.kind() == SyntaxKind::ReturnStmt)
            .unwrap()
            .children()
            .next()
            .unwrap();
        assert_eq!(
            evaluate(&value).to_bits(),
            f64::to_bits(expected),
            "{expression}"
        );
    }
    let result = parsed("ScriptName Sample\nFunction Run()\nReturn value As Int[]\nEndFunction\n");
    assert!(result.errors.is_empty(), "{:?}", result.errors);
}

#[test]
fn later_dialect_words_can_be_skyrim_names_in_statements() {
    let result = parsed(
        "ScriptName Sample\nFunction Run(Int Group)\nGroup = 1\nEndGroup(Group)\nEndFunction\n",
    );
    assert!(result.errors.is_empty(), "{:?}", result.errors);
}

#[test]
fn arguments_require_an_identifier_label_and_a_value_after_each_comma() {
    let valid = parsed(
        "ScriptName Sample\nFunction Run()\nCall(name \\ ; label\n = 1, value = Tick())\nEndFunction\n",
    );
    assert!(valid.errors.is_empty(), "{:?}", valid.errors);
    for call in [
        "Call(Tick() = 1)",
        "Call(1 = 2)",
        "Call(True = 1)",
        "Call(1,)",
    ] {
        let source = format!("ScriptName Sample\nFunction Run()\n{call}\nEndFunction\n");
        assert!(!parsed(&source).errors.is_empty(), "{call}");
    }
    let bad_signature = parsed("ScriptName Sample\nFunction Run(Int x,) Native\n");
    assert!(
        bad_signature
            .errors
            .iter()
            .any(|issue| { issue.kind == SyntaxErrorKind::Missing(SyntaxKind::Ident) })
    );
}

// Independent evaluation makes parser grouping observable without copying binding powers.
fn evaluate(node: &SyntaxNode) -> f64 {
    let children = node.children().collect::<Vec<_>>();
    let operator = node
        .children_with_tokens()
        .filter_map(rowan::NodeOrToken::into_token)
        .find(|token| !token.kind().is_trivia())
        .map_or_default(|token| token.text().to_string());
    match node.kind() {
        SyntaxKind::LiteralExpr => node.text().to_string().trim().parse().unwrap(),
        SyntaxKind::UnaryExpr => -evaluate(&children[0]),
        SyntaxKind::ParenExpr => evaluate(&children[0]),
        SyntaxKind::BinaryExpr => {
            let left = evaluate(&children[0]);
            if operator.eq_ignore_ascii_case("as") {
                return left;
            }
            let right = evaluate(&children[1]);
            match operator.as_str() {
                "+" => left + right,
                "*" => left * right,
                "==" => f64::from(left.partial_cmp(&right) == Some(std::cmp::Ordering::Equal)),
                "<" => f64::from(left < right),
                _ => panic!("unexpected operator {operator}"),
            }
        },
        _ => panic!("unexpected expression {node:?}"),
    }
}
