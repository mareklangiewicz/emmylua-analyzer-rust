//! Tests for the check_export checker (mirrors the test_export family from the old `diagnostic/test/inject_field_test.rs`).

use std::path::PathBuf;
use std::str::FromStr;
use std::sync::Arc;

use lsp_types::{NumberOrString, Uri};
use tokio_util::sync::CancellationToken;

use crate::DiagnosticCode;
use crate::{Emmyrc, LuaType, SemanticDatabase, SemanticModel, VirtualWorkspace};

use super::{Diagnostic, check_source, count_by_code};
use crate::check::{CheckConfig, check_file};

fn check_export(def_source: &str, use_source: &str) -> Vec<Diagnostic> {
    let emmyrc = Arc::new(Emmyrc::default());
    let mut db = SemanticDatabase::new();
    db.update_config(emmyrc.clone());

    let def_uri = Uri::from_str("file:///C:/ws/mod.lua").expect("def uri");
    db.set_file_content(&def_uri, Some(def_source.to_string()));
    let use_uri = Uri::from_str("file:///C:/ws/main.lua").expect("use uri");
    let use_file = db.set_file_content(&use_uri, Some(use_source.to_string()));
    db.update_main_root(PathBuf::from("C:/ws"));

    let model = SemanticModel::new(&db, use_file);
    let config = Arc::new(CheckConfig::new(&emmyrc));
    check_file(&model, config)
}

// 导出类表时应包含声明字段, 同时继续拒绝不存在的字段.
#[test]
fn test_export_declared_class_fields() {
    let source = r#"
        ---@class Shared
        ---@field value integer
        local M = {}
        return M
        "#;
    let mut ws = VirtualWorkspace::new();
    ws.def_file("mod.lua", source);
    assert_eq!(ws.expr_ty("require('mod').value"), LuaType::Integer);
    let diagnostics = check_export(
        source,
        r#"
        local shared = require 'mod'
        shared.value = 1
        return shared.value, shared.missing
        "#,
    );
    assert_eq!(
        count_by_code(&diagnostics, DiagnosticCode::UndefinedField),
        1,
        "{diagnostics:#?}"
    );
    assert_eq!(
        count_by_code(&diagnostics, DiagnosticCode::InjectField),
        0,
        "{diagnostics:#?}"
    );
}

/// `return { a = 1 }`: imported tables may only read/write fields on the export surface.
#[test]
fn test_export_table_literal() {
    let diags = check_export(
        "return { a = 1 }",
        r#"
        local a = require("mod")
        a.newField = 1
        "#,
    );
    assert_eq!(count_by_code(&diags, DiagnosticCode::InjectField), 1);

    let diags = check_export(
        "return { a = 1 }",
        r#"
        local a = require("mod")
        a.a = 2
        "#,
    );
    assert_eq!(count_by_code(&diags, DiagnosticCode::InjectField), 0);

    let diags = check_export(
        "return { a = 1 }",
        r#"
        local a = require("mod")
        local v = a.newField
        "#,
    );
    assert_eq!(count_by_code(&diags, DiagnosticCode::UndefinedField), 1);
}

/// `local export = {}; export.a = 1; return export`: runtime members are also part of the export surface.
#[test]
fn test_export_runtime_members() {
    let diags = check_export(
        r#"
        local export = {}
        export.a = 1
        return export
        "#,
        r#"
        local a = require("mod")
        a.a = 2
        "#,
    );
    assert_eq!(
        count_by_code(&diags, DiagnosticCode::InjectField),
        0,
        "diagnostics: {:?}",
        diags
    );

    let diags = check_export(
        r#"
        local export = {}
        export.a = 1
        return export
        "#,
        r#"
        local a = require("mod")
        a.newField = 1
        "#,
    );
    assert_eq!(count_by_code(&diags, DiagnosticCode::InjectField), 1);
}

/// Direct `require("mod").newField = 1`.
#[test]
fn test_export_direct_require() {
    let diags = check_export(
        "return { a = 1 }",
        r#"
        require("mod").newField = 1
        "#,
    );
    assert_eq!(count_by_code(&diags, DiagnosticCode::InjectField), 1);
}

/// Non-require local tables are unrestricted.
#[test]
fn test_local_table_not_limited() {
    let diags = check_source(
        r#"
        local t = {}
        t.newField = 1
        local v = t.another
        "#,
    );
    assert_eq!(count_by_code(&diags, DiagnosticCode::InjectField), 0);
    assert_eq!(count_by_code(&diags, DiagnosticCode::UndefinedField), 0);
}

/// A class's `---@field [string] V` index signature admits any name key: snacks' picker sources
/// (`---@class snacks.picker.sources.Config` + `---@field [string] ...`) register a custom source
/// as `require('snacks.picker.config.sources').mine = {...}`, which 0.25.1 accepted. An integer key
/// the signature does not cover is still an injection.
#[test]
fn test_export_class_index_signature_admits_keys() {
    let diags = check_export(
        r#"
        ---@class Srcs
        ---@field [string] { live: boolean? }
        local M = {}
        M.a = { live = true }
        return M
        "#,
        r#"
        local srcs = require("mod")
        srcs.mine = { live = false }
        srcs[1] = { live = true }
        "#,
    );
    assert_eq!(count_by_code(&diags, DiagnosticCode::InjectField), 1);
}

/// A module's table is fully known only when its file shows every way it gets fields (#138): a write
/// under a computed key, an `__index` that is not a known table, or another table assigned to the
/// exported local each give it fields the first literal does not show. A field that none of them can
/// give is still undefined, and reported once.
#[test]
fn test_export_table_its_file_opens_or_replaces() {
    // (module, a field it has, a field it can't have)
    let cells = [
        // Computed-key writes.
        (
            "local M = { a = 1 }\nfor _, n in ipairs(names()) do M[n] = function() end end\nreturn M",
            Some("info"),
            None,
        ),
        (
            "local M = { a = 1 }\nfunction M.add(k, v) M[k] = v end\nreturn M",
            Some("info"),
            None,
        ),
        (
            "local M = { a = 1 }\nfunction M:add(k, v) self[k] = v end\nreturn M",
            Some("info"),
            None,
        ),
        (
            "local n = names()\nreturn { a = 1, [n] = 2 }",
            Some("info"),
            None,
        ),
        // A computed key of a known value or kind gives only that.
        (
            "local n = 'info'\nlocal M = { a = 1 }\nM[n] = 1\nreturn M",
            Some("info"),
            Some("typo"),
        ),
        (
            "local M = { a = 1 }\nM[#M + 1] = 1\nreturn M",
            Some("a"),
            Some("typo"),
        ),
        // Removing a key, or writing one of a nested table, adds none.
        (
            "local M = { a = 1 }\nfunction M.drop(k) M[k] = nil end\nreturn M",
            Some("a"),
            Some("typo"),
        ),
        (
            "local M = { a = 1, sub = {} }\nfunction M.add(k, v) M.sub[k] = v end\nreturn M",
            Some("a"),
            Some("typo"),
        ),
        // Metatables.
        (
            "local M = { a = 1 }\nsetmetatable(M, { __index = function(_, k) return names()[k] end })\nreturn M",
            Some("info"),
            None,
        ),
        (
            "local M = { a = 1 }\nreturn setmetatable(M, { __index = function(_, k) return names()[k] end })",
            Some("info"),
            None,
        ),
        (
            "local M = setmetatable({ a = 1 }, names())\nreturn M",
            Some("info"),
            None,
        ),
        (
            "local base = { b = 2 }\nlocal M = { a = 1 }\nsetmetatable(M, { __index = base })\nreturn M",
            Some("b"),
            Some("typo"),
        ),
        (
            "local top = { c = 3 }\nlocal base = setmetatable({ b = 2 }, { __index = top })\n\
             local M = setmetatable({ a = 1 }, { __index = base })\nreturn M",
            Some("c"),
            Some("typo"),
        ),
        (
            "local M = { a = 1 }\nsetmetatable(M, { __call = function() end })\nreturn M",
            Some("a"),
            Some("typo"),
        ),
        (
            "local M = { a = 1 }\nM.__index = M\nsetmetatable(M, M)\nreturn M",
            Some("a"),
            Some("typo"),
        ),
        // Another table assigned to the exported local.
        (
            "local M = {}\nfunction M.first() end\nM = { info = function() end }\nreturn M",
            Some("info"),
            Some("typo"),
        ),
        (
            "local M = { a = 1 }\nif names() then M = names() end\nreturn M",
            Some("info"),
            None,
        ),
        // The local holds an instance of a class, whose fields are the declared ones.
        (
            "---@class Foo\n---@field a integer\nlocal Foo = {}\n---@return Foo\n\
             function Foo.new() return Foo end\nlocal M = Foo.new()\nreturn M",
            Some("a"),
            Some("typo"),
        ),
        // Nothing opens it.
        (
            "local M = { a = 1 }\nfunction M.f() end\nreturn M",
            Some("f"),
            Some("typo"),
        ),
    ];
    let mut wrong = Vec::new();
    for (module, present, absent) in cells {
        for (field, undefined) in present
            .map(|field| (field, 0))
            .into_iter()
            .chain(absent.map(|field| (field, 1)))
        {
            for usage in [
                format!("local m = require('mod')\nm.{field}('x')"),
                format!("local m = require('mod')\nlocal v = m.{field}\nreturn v"),
            ] {
                let mut ws = VirtualWorkspace::new_with_init_std_lib();
                ws.def_file("mod.lua", module);
                let file_id = ws.def_file("main.lua", &usage);
                let diagnostics = ws
                    .analysis
                    .diagnose_file(file_id, CancellationToken::new())
                    .unwrap_or_default();
                let count = |code: DiagnosticCode| {
                    let code = Some(NumberOrString::String(code.get_name().to_string()));
                    diagnostics.iter().filter(|d| d.code == code).count()
                };
                let reported = count(DiagnosticCode::UndefinedField);
                if reported != undefined {
                    wrong.push(format!(
                        "{reported} for {undefined} undefined: {usage}\n{module}"
                    ));
                }
                if undefined == 0 && count(DiagnosticCode::NeedCheckNil) != 0 {
                    wrong.push(format!("may be nil: {usage}\n{module}"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n---\n"));
}
