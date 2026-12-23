//! The formula evaluator and its whitelist.
#![allow(clippy::unwrap_used)]

use cyberarche_domain::formula::{FormulaValue, evaluate_formula, validate_formula};
use cyberarche_domain::{DomainError, DomainResult};
use serde_json::{Value, json};

fn evaluate(source: &str, properties: &Value) -> DomainResult<FormulaValue> {
    let resolve = |name: &str| FormulaValue::from(&properties[name]);
    evaluate_formula(source, &resolve, "2026-01-01T00:00:00Z".parse().unwrap())
}

#[track_caller]
fn check(properties: Value, expected: &[(&str, Value)]) {
    for (source, value) in expected {
        let result = evaluate(source, &properties).unwrap();
        // Numbers compare by value: 1 and 1.0 are the same result.
        let result = result.to_json();
        let equal = match (result.as_f64(), value.as_f64()) {
            (Some(a), Some(b)) => a == b,
            _ => result == *value,
        };
        assert!(equal, "{source} = {result}, expected {value}");
    }
}

#[track_caller]
fn assert_rejected<T: std::fmt::Debug>(source: &str, result: DomainResult<T>) {
    assert!(
        matches!(result, Err(DomainError::ValidationFailed(_))),
        "{source}: {result:?}"
    );
}

#[test]
fn arithmetic_over_props() {
    check(
        json!({"Price": 10, "Qty": 3}),
        &[
            (r#"prop("Price") * prop("Qty")"#, json!(30)),
            (r#"prop("Price") + prop("Qty")"#, json!(13)),
            (r#"prop("Price") - prop("Qty")"#, json!(7)),
            (r#"prop("Price") % prop("Qty")"#, json!(1)),
            (r#"prop("Qty") ** 2"#, json!(9)),
            (r#"-prop("Qty")"#, json!(-3)),
        ],
    );
}

#[test]
fn conditional_if_function_and_ternary() {
    let call = r#"if(prop("Done"), "yes", "no")"#;
    check(
        json!({"Done": true}),
        &[
            (call, json!("yes")),
            (r#""a" if prop("Done") else "b""#, json!("a")),
            (r#"1 if (prop("Done")) else 2"#, json!(1)),
        ],
    );
    check(json!({"Done": false}), &[(call, json!("no"))]);
}

#[test]
fn comparisons_and_boolean_logic() {
    check(
        json!({"Score": 7}),
        &[
            (r#"prop("Score") > 5"#, json!(true)),
            (r#"prop("Score") >= 7 and prop("Score") < 10"#, json!(true)),
            (r#"prop("Score") < 5 or prop("Score") == 7"#, json!(true)),
            (r#"not (prop("Score") > 5)"#, json!(false)),
        ],
    );
}

#[test]
fn dates_days_between_and_now() {
    check(
        json!({"Due": "2026-01-11"}),
        &[
            (r#"days_between(now(), prop("Due"))"#, json!(10)),
            (
                r#"days_between(date("2026-01-01"), date("2026-01-04"))"#,
                json!(3),
            ),
            (r#"days_between(now(), prop("Missing"))"#, Value::Null),
        ],
    );
}

#[test]
fn string_and_numeric_functions() {
    check(
        json!({"First": "ab", "Qty": 3}),
        &[
            (r#"concat(prop("First"), "-", prop("Qty"))"#, json!("ab-3")),
            (r#"length(prop("First"))"#, json!(2)),
            (r#"contains(prop("First"), "a")"#, json!(true)),
            (r#"upper(prop("First"))"#, json!("AB")),
            (r#"lower("HELLO")"#, json!("hello")),
            ("round(10 / 3, 2)", json!(3.33)),
            ("abs(-4)", json!(4)),
            ("min(3, 1, 2)", json!(1)),
            ("max(3, 1, 2)", json!(3)),
            (r#"number("42")"#, json!(42)),
            (r#"number("nope")"#, Value::Null),
            ("min()", Value::Null),
            (r#"length(prop("Missing"))"#, json!(0)),
        ],
    );
}

#[test]
fn degrades_to_none_on_bad_input() {
    check(
        json!({"Price": 10}),
        &[
            (r#"prop("Missing") * 2"#, Value::Null),
            (r#"prop("Price") / 0"#, Value::Null),
            (r#"prop("Price") % 0"#, Value::Null),
            (r#"prop("Missing") - 1"#, Value::Null),
        ],
    );
}

#[test]
fn title_and_constants() {
    check(
        json!({"Title": "My Title"}),
        &[
            (r#"prop("Title")"#, json!("My Title")),
            ("True and False", json!(false)),
            ("None", Value::Null),
        ],
    );
}

#[test]
fn validate_rejects_unsafe_or_unsupported() {
    let sources = [
        r#"__import__("os")"#,
        "prop.__class__",
        r#"prop("x").__class__"#,
        "os",
        "x[0]",
        "lambda: 1",
        "[1, 2, 3]",
        "(1, 2)",
        "{1: 2}",
        "{1, 2}",
        "[n for n in range(3)]",
        "foo(1)",
        "open('/etc/passwd')",
        "round(1, n=2)",
        "prop('x') := 1",
        "1;2",
    ];
    for source in sources {
        assert_rejected(source, validate_formula(source));
    }
}

#[test]
fn validate_rejects_syntax_error() {
    assert_rejected("prop(", validate_formula("prop("));
}

#[test]
fn validate_rejects_unterminated_string() {
    let source = r#"concat("oops"#;
    assert_rejected(source, validate_formula(source));
    let source = r#"concat("oops)"#;
    assert_rejected(source, validate_formula(source));
}

#[test]
fn evaluate_bare_name_does_not_execute() {
    assert_rejected("os", evaluate("os", &json!({})));
}

#[test]
fn evaluator_value_edge_cases() {
    check(
        json!({"N": 3}),
        &[
            (r#"length(prop("N"))"#, json!(1)),
            ("date(123)", Value::Null),
            (r#"days_between("garbage", now())"#, Value::Null),
            ("0 or None", Value::Null),
            (r#"number(prop("N"))"#, json!(3)),
        ],
    );
}

#[test]
fn validate_accepts_supported_forms() {
    let sources = [
        r#"prop("Price") * prop("Qty") + 1"#,
        r#"if(prop("Done"), "yes", "no")"#,
        r#""a" if prop("Done") else "b""#,
        r#"days_between(now(), prop("Due"))"#,
        r#"concat(prop("A"), upper(prop("B")))"#,
        "min(1, 2, max(3, 4))",
    ];
    for source in sources {
        assert!(validate_formula(source).is_ok(), "{source}");
    }
}

#[test]
fn evaluate_never_executes_unsafe_call() {
    let source = r#"__import__("os")"#;
    assert_rejected(source, evaluate(source, &json!({})));
}
