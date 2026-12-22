//! Tests for the param_count / check_return_count / incomplete_signature_doc checkers.

use crate::DiagnosticCode;
use crate::Emmyrc;
use crate::VirtualWorkspace;

use super::{
    Diagnostic, check_source, check_source_with_emmyrc, check_source_with_std, count_by_code,
    messages_by_code,
};

fn check_with_codes(source: &str, codes: &[DiagnosticCode]) -> Vec<Diagnostic> {
    let mut emmyrc = Emmyrc::default();
    for code in codes {
        emmyrc.diagnostics.enables.push(*code);
    }
    check_source_with_emmyrc(source, emmyrc)
}

/// Fewer arguments than required parameters → MissingParameter.
#[test]
fn test_param_count_missing() {
    let diagnostics =
        check_source("---@param a number\n---@param b number\nlocal function f(a, b) end\nf(1)");
    assert_eq!(
        count_by_code(&diagnostics, DiagnosticCode::MissingParameter),
        1
    );
}

/// More arguments than parameters → RedundantParameter.
#[test]
fn test_param_count_redundant() {
    let diagnostics = check_source("---@param a number\nlocal function f(a) end\nf(1, 2)");
    assert_eq!(
        count_by_code(&diagnostics, DiagnosticCode::RedundantParameter),
        1
    );
}

/// Count matches: not reported.
#[test]
fn test_param_count_ok() {
    let diagnostics =
        check_source("---@param a number\n---@param b number\nlocal function f(a, b) end\nf(1, 2)");
    assert_eq!(
        count_by_code(&diagnostics, DiagnosticCode::MissingParameter),
        0
    );
    assert_eq!(
        count_by_code(&diagnostics, DiagnosticCode::RedundantParameter),
        0
    );
}

#[test]
#[ignore = "Known bug before ef507415: argument counts and forwarded variadic arguments"]
fn test_assigned_function_overloads_keep_optional_and_variadic_counts() {
    for definition in [
        "local accept = function(first, second) return first, second end",
        "accept = function(first, second) return first, second end",
    ] {
        for (overload, arguments, expected) in [
            ("fun(value?: string)", "", None),
            ("fun(value?: string)", "'text'", None),
            ("fun(value?: string)", "1, 2", None),
            (
                "fun(value?: string)",
                "1, 2, 3",
                Some(DiagnosticCode::RedundantParameter),
            ),
            ("fun(...: string)", "'a', 'b', 'c'", None),
            (
                "fun(...: string)",
                "42, 'a', 'b'",
                Some(DiagnosticCode::ParamTypeMismatch),
            ),
        ] {
            let diagnostics = check_source(&format!(
                r#"
                ---@class Module
                local module = {{}}
                ---@param first number
                ---@param second number
                ---@overload {overload}
                {definition}
                accept({arguments})
                return module
                "#,
            ));
            let codes = diagnostics.iter().map(|d| d.code).collect::<Vec<_>>();
            assert_eq!(
                codes,
                expected.into_iter().collect::<Vec<_>>(),
                "{definition}, {overload}, {arguments}: {diagnostics:?}"
            );
        }
    }
}

#[test]
#[ignore = "Known bug before ef507415: argument counts and forwarded variadic arguments"]
fn test_declared_function_counts_take_precedence_over_implementation_overloads() {
    for (call, missing) in [
        ("accept()", true),
        ("accept(42)", false),
        ("alias()", true),
        ("alias(42)", false),
        ("pcall(accept)", true),
        ("pcall(accept, 42)", false),
    ] {
        let mut ws = VirtualWorkspace::new_with_init_std_lib();
        assert_eq!(
            ws.has_no_diagnostic(
                DiagnosticCode::MissingParameter,
                &format!(
                    r#"
                    ---@type fun(value: number)
                    ---@overload fun()
                    local accept = function(value) end
                    local alias = accept
                    {call}
                    "#,
                ),
            ),
            !missing,
            "{call}"
        );
    }
}

#[test]
#[ignore = "Known bug before ef507415: argument counts and forwarded variadic arguments"]
fn test_forwarded_varargs_reject_impossible_overload_counts() {
    for (annotation, call, redundant) in [
        ("", "accept(...)", false),
        ("", "accept({value = 2}, ...)", false),
        ("", "accept({value = 2}, true, ...)", true),
        ("", "accept({value = 'text'}, true, ...)", true),
        ("", "accept(..., {value = 2})", true),
        ("", "accept({value = 2}, (...))", true),
        ("---@param ... [boolean, boolean]...", "accept(...)", true),
    ] {
        let diagnostics = check_source(&format!(
            r#"
            ---@type fun() | fun(fields: {{value: number}})
            local accept
            {annotation}
            local function forward(...)
                {call}
            end
            return forward
            "#,
        ));
        assert_eq!(
            count_by_code(&diagnostics, DiagnosticCode::RedundantParameter) > 0,
            redundant,
            "{annotation}, {call}: {diagnostics:?}"
        );
        if !redundant {
            assert!(diagnostics.is_empty(), "{diagnostics:?}");
        }
    }
}

#[test]
#[ignore = "Known bug before ef507415: argument counts and forwarded variadic arguments"]
fn test_pcall_forwarded_varargs_reject_impossible_overload_counts() {
    for (annotation, call, redundant) in [
        ("", "pcall(accept, ...)", false),
        ("", "pcall(accept, {value = 2}, ...)", false),
        ("", "pcall(accept, {value = 2}, true, ...)", true),
        ("", "pcall(accept, {value = 'text'}, true, ...)", true),
        ("", "pcall(accept, ..., {value = 2})", true),
        ("", "pcall(accept, {value = 2}, (...))", true),
        (
            "---@param ... [boolean, boolean]...",
            "pcall(accept, ...)",
            true,
        ),
    ] {
        let mut ws = VirtualWorkspace::new_with_init_std_lib();
        assert_eq!(
            ws.has_no_diagnostic(
                DiagnosticCode::RedundantParameter,
                &format!(
                    r#"
                    ---@type fun() | fun(fields: {{[string]: number}})
                    local accept
                    {annotation}
                    local function forward(...)
                        {call}
                    end
                    return forward
                    "#,
                ),
            ),
            !redundant,
            "{annotation}, {call}"
        );
    }
}

#[test]
#[ignore = "Known bug before ef507415: argument counts and forwarded variadic arguments"]
fn test_pcall_callback_counts_keep_method_receivers() {
    for (call, missing) in [
        ("pcall(mod.accept, mod, 42)", false),
        ("pcall(mod.accept, mod)", true),
    ] {
        let mut ws = VirtualWorkspace::new_with_init_std_lib();
        assert_eq!(
            ws.has_no_diagnostic(
                DiagnosticCode::MissingParameter,
                &format!(
                    r#"
                    local mod = {{}}
                    ---@param value number
                    function mod:accept(value) return self, value end
                    {call}
                    "#,
                ),
            ),
            !missing,
            "{call}"
        );
    }
}

#[test]
fn test_local_pcall_uses_its_own_parameters() {
    let diagnostics = check_source(
        r#"
        local function pcall(callback, value) return callback, value end
        pcall(function() end, 42)
        "#,
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
#[ignore = "Known bug before ef507415: argument counts and forwarded variadic arguments"]
fn test_variadic_tuple_tails_keep_unbounded_argument_counts() {
    for callee in ["accept(", "pcall(accept, "] {
        for (pack, values, redundant) in [
            ("[number, string...]...", "42", false),
            ("[number, string...]...", "42, 'a', 'b'", false),
            ("[number, string...]...", "42, 'a', 'b', 'c'", false),
            ("[number, string]...", "42, 'a'", false),
            ("[number, string]...", "42, 'a', 'b'", true),
        ] {
            let mut ws = VirtualWorkspace::new_with_init_std_lib();
            assert_eq!(
                ws.has_no_diagnostic(
                    DiagnosticCode::RedundantParameter,
                    &format!(
                        r#"
                        ---@param ... {pack}
                        local function accept(...) return ... end
                        {callee}{values})
                        "#,
                    ),
                ),
                !redundant,
                "{pack}, {callee}{values})"
            );
        }
    }
}

/// Colon method call: the `self` slot is implicitly supplied by the receiver and does not count as an argument → not reported.
#[test]
fn test_param_count_colon_call_self_slot() {
    let diagnostics = check_source(
        "---@class C\n---@field get fun(self: self, a: number): C?\n---@type C\nlocal c\nlocal _x = c:get(1)",
    );
    assert_eq!(
        count_by_code(&diagnostics, DiagnosticCode::MissingParameter),
        0
    );
    assert_eq!(
        count_by_code(&diagnostics, DiagnosticCode::RedundantParameter),
        0
    );
}

/// Colon method call missing argument (other than self) → still reports MissingParameter.
#[test]
fn test_param_count_colon_call_missing() {
    let diagnostics = check_source(
        "---@class C\n---@field get fun(self: self, a: number, b: string): C?\n---@type C\nlocal c\nlocal _x = c:get(1)",
    );
    assert_eq!(
        count_by_code(&diagnostics, DiagnosticCode::MissingParameter),
        1
    );
}

/// Colon-defined method called with colon: the implicit self must not be counted as an extra argument.
#[test]
fn test_param_count_colon_define_colon_call_ok() {
    let diagnostics = check_source(
        "---@class C
local C = {}
---@param a number
function C:name(a) end
C:name(1)",
    );
    assert_eq!(
        count_by_code(&diagnostics, DiagnosticCode::RedundantParameter),
        0
    );
    assert_eq!(
        count_by_code(&diagnostics, DiagnosticCode::MissingParameter),
        0
    );
}

/// Colon-defined method called with too many args should still report redundant.
#[test]
fn test_param_count_colon_define_colon_call_redundant() {
    let diagnostics = check_source(
        "---@class C
local C = {}
---@param a number
function C:name(a) end
C:name(1, 2)",
    );
    assert_eq!(
        count_by_code(&diagnostics, DiagnosticCode::RedundantParameter),
        1
    );
}

/// Colon-defined method called with dot and explicit self should be valid.
#[test]
fn test_param_count_colon_define_dot_call_with_self_ok() {
    let diagnostics = check_source(
        "---@class C
local C = {}
---@param a number
function C:name(a) end
C.name(C, 1)",
    );
    assert_eq!(
        count_by_code(&diagnostics, DiagnosticCode::RedundantParameter),
        0
    );
    assert_eq!(
        count_by_code(&diagnostics, DiagnosticCode::MissingParameter),
        0
    );
}

#[test]
fn test_table_insert_overload_accepts_both_forms() {
    let mut ws = VirtualWorkspace::new_with_init_std_lib();
    assert!(ws.has_no_diagnostic(
        DiagnosticCode::RedundantParameter,
        r#"
        local t = {}
        table.insert(t, 1)
        table.insert(t, 1, 2)
        "#
    ));
}

/// Colon-defined method called with dot but missing the explicit self should report missing.
#[test]
fn test_param_count_colon_define_dot_call_missing_self() {
    let diagnostics = check_source(
        "---@class C
local C = {}
---@param a number
function C:name(a) end
C.name(1)",
    );
    assert_eq!(
        count_by_code(&diagnostics, DiagnosticCode::MissingParameter),
        1
    );
}

/// `@return` annotates 2 values but only 1 is returned → MissingReturnValue.
#[test]
fn test_return_count_missing_value() {
    let diagnostics =
        check_source("---@return number\n---@return string\nlocal function f()\n    return 1\nend");
    assert_eq!(
        count_by_code(&diagnostics, DiagnosticCode::MissingReturnValue),
        1
    );
}

/// Annotates 1 value but returns 2 → RedundantReturnValue.
#[test]
fn test_return_count_redundant_value() {
    let diagnostics = check_source("---@return number\nlocal function f()\n    return 1, 's'\nend");
    assert_eq!(
        count_by_code(&diagnostics, DiagnosticCode::RedundantReturnValue),
        1
    );
}

/// No return statement but the annotation requires a return value → MissingReturn.
#[test]
fn test_return_count_missing_return() {
    let diagnostics = check_source("---@return number\nlocal function f()\n    local x = 1\nend");
    assert_eq!(
        count_by_code(&diagnostics, DiagnosticCode::MissingReturn),
        1
    );
}

/// Function missing doc comment → IncompleteSignatureDoc (disabled by default, explicitly enabled).
#[test]
fn test_incomplete_signature_doc_missing_comment() {
    let diagnostics = check_with_codes(
        "local function f(a)\nend",
        &[DiagnosticCode::IncompleteSignatureDoc],
    );
    assert_eq!(
        count_by_code(&diagnostics, DiagnosticCode::IncompleteSignatureDoc),
        1
    );
}

/// Parameter missing `@param` annotation → reported.
#[test]
fn test_incomplete_signature_doc_missing_param() {
    let diagnostics = check_with_codes(
        "---@return number\nlocal function f(a)\n    return 1\nend",
        &[DiagnosticCode::IncompleteSignatureDoc],
    );
    assert_eq!(
        count_by_code(&diagnostics, DiagnosticCode::IncompleteSignatureDoc),
        1
    );
}

/// The checker path must use the same constructor `strip_self` semantics as VM
/// call inference: `strip_self = false` keeps the explicit receiver argument.
#[test]
fn test_constructor_checker_honors_strip_self() {
    let mut ws = VirtualWorkspace::new();
    ws.def_file(
        "init.lua",
        r#"
        ---@class Attribute
        ---@class constructor: Attribute
        ---@overload fun(name: string, root_class?: string, strip_self?: boolean, return_mode?: "self"|"doc"|"default")

        ---@generic T
        ---@[constructor("__init", nil, false)]
        ---@param name `T`
        ---@return T
        function class(name) end

        ---@class ClassA
        ClassA = class("ClassA")

        ---@param value number
        function ClassA:__init(value) end
        "#,
    );

    assert!(!ws.has_no_diagnostic(DiagnosticCode::MissingParameter, "ClassA(1)"));
    assert!(ws.has_no_diagnostic(DiagnosticCode::MissingParameter, "ClassA({}, 1)"));
}

/// An optional param before a required one does not lower the minimum: the required `x` sits in
/// slot 2, so a call filling only slot 1 misses it (#78). The minimum is the last required
/// param's position, not the number of required params. 0.25.1 reports each of these.
#[test]
fn test_optional_param_before_required_does_not_lower_the_minimum() {
    let head = "local M = {}\n---@param a any?\n---@param x number\nfunction M.f(a, x) end\n---@param a number?\n---@param x number\nfunction M.h(a, x) end\n";
    for (call, found) in [("M:f()", 1), ("M.f(1)", 1), ("M.h(1)", 1), ("M.f()", 0)] {
        let diagnostics = check_source(&format!("{head}{call}\n"));
        assert_eq!(
            messages_by_code(&diagnostics, DiagnosticCode::MissingParameter),
            vec![format!("expected at least 2 parameters but found {found}")],
            "{call}"
        );
    }
}

/// The prefix spelling `...T` declares any number of values, as `T...` does (#118).
#[test]
fn test_prefix_variadic_type_takes_any_count() {
    for (doc, returned, extra) in [
        ("---@return ...any", "1, 2, 3", 0),
        ("---@return any ...", "1, 2, 3", 0),
        ("---@return ...integer", "1, 2", 0),
        ("---@return ...integer[]", "{ 1 }, { 2 }", 0),
        ("---@return string, ...any", "'', 1, 2", 0),
        ("---@type fun(): ...any", "1, 2", 0),
        ("---@type fun(): string, ...any", "'', 1, 2", 0),
        ("---@type fun(): (...any)", "1, 2", 0),
        // Controls: one declared value.
        ("---@return any", "1, 2", 1),
        ("---@type fun(): any", "1, 2", 1),
    ] {
        let source = format!("{doc}\nlocal f = function() return {returned} end\nreturn f");
        let diagnostics = check_source(&source);
        assert_eq!(
            count_by_code(&diagnostics, DiagnosticCode::RedundantReturnValue),
            extra,
            "{doc}: {diagnostics:?}"
        );
    }

    for (param, extra) in [
        ("x: ...integer", 0),
        ("x: integer...", 0),
        ("x: integer", 1),
    ] {
        let source = format!("---@param g fun({param})\nlocal function f(g) g(1, 2) end\nreturn f");
        let diagnostics = check_source(&source);
        assert_eq!(
            count_by_code(&diagnostics, DiagnosticCode::RedundantParameter),
            extra,
            "{param}: {diagnostics:?}"
        );
    }
}

/// A last call whose callee has no known signature may give any number of values, so it cannot
/// prove that one is missing (#120). One known value, or one written too many, still reports.
#[test]
fn test_call_of_unknown_callee_does_not_prove_a_missing_value() {
    for (call, clean) in [
        ("any_fn()", true),
        ("any_fn.member()", true),
        ("any_fn:method()", true),
        ("mod.get()", true),
        ("bare_fn()", true),
        ("undefined_fn()", true),
        ("many()", true),
        // Exactly one value.
        ("one()", false),
        ("(any_fn())", false),
        ("(mod.get())", false),
        ("any_fn", false),
    ] {
        for (code, body) in [
            (DiagnosticCode::MissingReturnValue, format!("return {call}")),
            (
                DiagnosticCode::MissingParameter,
                format!("two({call})\nreturn '', ''"),
            ),
        ] {
            let source = format!(
                r#"
            local mod = require("no.such")
            ---@param a integer
            ---@param b integer
            local function two(a, b) return a, b end
            ---@param any_fn any
            ---@param bare_fn function
            ---@param one fun(): any
            ---@param many fun(): any...
            ---@return string, string
            local function f(any_fn, bare_fn, one, many)
                {body}
            end
            return {{ f, mod, two }}
            "#
            );
            let diagnostics = check_source(&source);
            let count = count_by_code(&diagnostics, code);
            assert_eq!(count == 0, clean, "{body}: {diagnostics:?}");
        }
    }

    for (call, count) in [
        ("two(1, 2, any_fn())", 1),
        ("two(any_fn(), 2, 3)", 1),
        ("two(any_fn(), 2)", 0),
        ("two(1, any_fn())", 0),
    ] {
        let source = format!(
            "---@param a integer\n---@param b integer\nlocal function two(a, b) return a, b end\n---@param any_fn any\nlocal function f(any_fn) {call} end\nreturn f"
        );
        let diagnostics = check_source(&source);
        assert_eq!(
            count_by_code(&diagnostics, DiagnosticCode::RedundantParameter),
            count,
            "{call}: {diagnostics:?}"
        );
        assert_eq!(
            count_by_code(&diagnostics, DiagnosticCode::MissingParameter),
            0,
            "{call}: {diagnostics:?}"
        );
    }
}

/// A last call that gives one of several rows of values counts as a `return` counts it: an
/// error must hold for every row, not for the union taken as one value (#129).
#[test]
fn test_last_call_with_several_return_rows_counts_each_row() {
    for (call, missing) in [
        // Two or three values. An argument that starts within the params is never redundant.
        ("two(either(true))", 0),
        ("two(rows())", 0),
        ("two(1, rows())", 0),
        ("two(aliased())", 0),
        ("three(rows())", 0),
        ("four(rows())", 1),
        ("four(1, rows())", 0),
        ("one(rows())", 0),
        // One value or two.
        ("two(maybe())", 0),
        ("one(maybe())", 0),
        ("three(maybe())", 1),
        // Not last, or in parentheses: one value.
        ("two((rows()))", 1),
        ("two(rows(), 2)", 0),
        // A single row.
        ("two(pair())", 0),
        ("two(single())", 1),
    ] {
        let source = format!(
            r#"
            ---@alias Rows (fun(): integer, integer)|(fun(): integer, integer, integer)
            ---@param a integer
            local function one(a) return a end
            ---@param a integer
            ---@param b integer
            local function two(a, b) return a, b end
            ---@param a integer
            ---@param b integer
            ---@param c integer
            local function three(a, b, c) return a, b, c end
            ---@param a integer
            ---@param b integer
            ---@param c integer
            ---@param d integer
            local function four(a, b, c, d) return a, b, c, d end
            local function either(c)
                if c then return 1, 2, 3 end
                return 1, 2
            end
            ---@param rows (fun(): integer, integer)|(fun(): integer, integer, integer)
            ---@param aliased Rows
            ---@param maybe (fun(): integer)|(fun(): integer, integer)
            ---@param pair fun(): integer, integer
            ---@param single fun(): integer
            local function f(rows, aliased, maybe, pair, single)
                {call}
            end
            return {{ f, one, two, three, four, either }}
            "#
        );
        let diagnostics = check_source(&source);
        assert_eq!(
            (
                count_by_code(&diagnostics, DiagnosticCode::MissingParameter),
                count_by_code(&diagnostics, DiagnosticCode::RedundantParameter),
            ),
            (missing, 0),
            "{call}: {diagnostics:?}"
        );
    }
}

/// A bare `fun(): ...` declares any number of values, as `fun(): ...any` does (#123).
#[test]
fn test_bare_vararg_return_takes_any_count() {
    for (doc, returned, extra, missing) in [
        ("---@type fun(): ...", "1, 2", 0, 0),
        ("---@type fun(): ...", "", 0, 0),
        ("---@type fun(a: integer): ...", "1, 2, 3", 0, 0),
        ("---@type fun(): ... any number of values", "1, 2", 0, 0),
        ("---@type fun(): string, ...", "'', 1, 2", 0, 0),
        // Controls: the values before the pack still count.
        ("---@type fun(): string, ...", "", 0, 1),
        // A bare `...` before another value is one slot, as `...any` there is.
        ("---@type fun(): ..., string", "'x'", 0, 1),
        ("---@type fun(): ..., string", "1, 'x'", 0, 0),
        ("---@type fun(): any", "1, 2", 1, 0),
    ] {
        let source = format!("{doc}\nlocal f = function() return {returned} end\nreturn f");
        let diagnostics = check_source(&source);
        assert_eq!(
            (
                count_by_code(&diagnostics, DiagnosticCode::RedundantReturnValue),
                count_by_code(&diagnostics, DiagnosticCode::MissingReturnValue),
            ),
            (extra, missing),
            "{doc}: {diagnostics:?}"
        );
    }
}

/// A local function with no declared returns that forwards a call of unknown count has an
/// unknown count too, a wrapper of it as well (#125). A wrapper that cuts the call to one value,
/// returns a value that is not a call, or declares its returns still counts.
#[test]
fn test_wrapper_of_unknown_call_does_not_prove_a_missing_value() {
    for (call, clean) in [
        ("wrap(1)", true),
        ("wrap2(1)", true),
        ("maybe(1)", true),
        ("plain(1)", true),
        ("second(1)", true),
        ("rec(1)", false),
        // Exactly one value.
        ("cut(1)", false),
        ("index(1)", false),
        ("declared(1)", false),
        ("(wrap(1))", false),
        // Declared by its overloads, or defined again by a function statement.
        ("overloaded(1)", false),
        ("redefined(1)", false),
    ] {
        for (code, body) in [
            (DiagnosticCode::MissingReturnValue, format!("return {call}")),
            (
                DiagnosticCode::MissingParameter,
                format!("two({call})\nreturn '', ''"),
            ),
        ] {
            let source = format!(
                r#"
            local mod = require("no.such")
            ---@param a integer
            ---@param b integer
            local function two(a, b) return a, b end
            local function wrap(x) return mod.get(x) end
            local function wrap2(x) return wrap(x) end
            local function maybe(x) if x then return 1 end return mod.get(x) end
            local plain = function(x) return mod.get(x) end
            local first, second = 1, function(x) return mod.get(x) end
            local function rec(x) if x then return rec(x) end return 1 end
            local function cut(x) return (mod.get(x)) end
            local function index(x) return mod[x] end
            ---@return any
            local function declared(x) return mod.get(x) end
            ---@overload fun(x: string): integer
            ---@overload fun(x: integer): integer
            local function overloaded(x) return mod.get(x) end
            local function redefined(x) return mod.get(x) end
            function redefined(x) return x end
            ---@return string, string
            local function f()
                {body}
            end
            return {{ f, two, wrap, wrap2, maybe, plain, first, second, rec, cut, index, declared, overloaded, redefined }}
            "#
            );
            let diagnostics = check_source(&source);
            let count = count_by_code(&diagnostics, code);
            assert_eq!(count == 0, clean, "{body}: {diagnostics:?}");
        }
    }
}

/// Review of #125: a wrapper's open count keeps the values it gives before the forwarded call
/// and checks no value past them, and only an unannotated local that is never reassigned is
/// followed. Each row: a body under its `---@return`, the code, and how often it reports.
#[test]
fn test_wrapper_of_unknown_call_keeps_its_own_values() {
    for (ret, body, code, count) in [
        // The values before the forwarded call still count, and nothing past them is checked.
        (
            "integer",
            "return pre(1)",
            DiagnosticCode::RedundantReturnValue,
            1,
        ),
        (
            "integer, string",
            "return maybe(1)",
            DiagnosticCode::ReturnTypeMismatch,
            0,
        ),
        (
            "integer, integer",
            "return smaybe(1)",
            DiagnosticCode::ReturnTypeMismatch,
            1,
        ),
        // Not followed: reassigned, typed by `---@type`, a global.
        (
            "string, string",
            "return reassigned(1)",
            DiagnosticCode::MissingReturnValue,
            1,
        ),
        (
            "string, string",
            "return typed(1)",
            DiagnosticCode::MissingReturnValue,
            1,
        ),
        (
            "string, string",
            "two(typed(1)) return '', ''",
            DiagnosticCode::MissingParameter,
            1,
        ),
        (
            "string, string",
            "return gwrap(1)",
            DiagnosticCode::MissingReturnValue,
            1,
        ),
    ] {
        let source = format!(
            r#"
            local mod = require("no.such")
            ---@param a integer
            ---@param b integer
            local function two(a, b) return a, b end
            local function pre(x) return 1, 2, mod.get(x) end
            local function maybe(x) if x then return 1 end return mod.get(x) end
            local function smaybe(x) if x then return "s" end return mod.get(x) end
            local reassigned = function(x) return mod.get(x) end
            reassigned = function(x) return x end
            ---@type fun(x: any): integer
            local typed = function(x) return mod.get(x) end
            function gwrap(x) return mod.get(x) end
            ---@return {ret}
            local function f()
                {body}
            end
            return {{ f, two, pre, maybe, smaybe, reassigned, typed }}
            "#
        );
        let diagnostics = check_source(&source);
        assert_eq!(
            count_by_code(&diagnostics, code),
            count,
            "{ret} / {body}: {diagnostics:?}"
        );
    }
}

/// Review of #123: a bare `...` before another return of a `__pairs` iterator keeps its slot, as
/// `...any` does, so the loop variables after it do not shift.
#[test]
fn test_bare_vararg_keeps_its_iterator_slot() {
    for dots in ["...", "...any"] {
        let source = format!(
            r#"
            ---@class B
            local B = {{}}
            ---@return fun(): {dots}, string, boolean
            function B:__pairs() end
            ---@param b B
            ---@return table
            local function g(b)
                local r = {{}}
                for _, v in pairs(b) do r.z = v end
                return r
            end
            return g
            "#
        );
        let diagnostics = check_source_with_std(&source);
        let count = count_by_code(&diagnostics, DiagnosticCode::AssignTypeMismatch);
        assert_eq!(count, 0, "{dots}: {diagnostics:?}");
    }
}
