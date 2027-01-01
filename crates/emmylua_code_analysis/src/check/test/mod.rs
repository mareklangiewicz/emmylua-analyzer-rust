//! Diagnostic tests for check (mirrors the old `diagnostic/test` via the new SemanticDatabase → check_file path).

mod access_invisible_test;
mod analyze_error_test;
mod assign_type_mismatch_test;
mod attribute_check_test;
mod await_in_sync_test;
mod boolean_compatibility_test;
mod call_non_callable_test;
mod cast_type_mismatch_test;
mod check_export_test;
mod check_return_count_test;
mod circle_doc_class_test;
mod code_style;
mod code_style_test;
mod deprecated_test;
mod disable_line_test;
mod duplicate_field_test;
mod duplicate_index_test;
mod duplicate_require_test;
mod duplicate_type_test;
mod enum_flags_test;
mod enum_value_mismatch_test;
mod generic_constraint_mismatch_test;
mod global_in_non_module_test;
mod incomplete_signature_doc_test;
mod inject_field_test;
mod length_operator_test;
mod local_const_reassign_test;
mod misc_checker_test;
mod missing_fields_test;
mod missing_parameter_test;
mod need_check_nil_test;
mod param_count_test;
mod param_type_check_test;
mod readonly_test;
mod redefined_local_test;
mod redundant_parameter_test;
mod reentry_test;
mod require_module_visibility_test;
mod required_field_presence_test;
mod return_type_mismatch_test;
mod std_version_test;
mod syntax_error_test;
mod type_access_modifier_test;
mod type_mismatch_test;
mod unbalanced_assignments_test;
mod undefined_doc_param_test;
mod undefined_field_test;
mod undefined_global_test;
mod union_member_argument_test;
mod unknown_doc_tag_test;
mod unnecessary_assert_test;
mod unnecessary_if_test;
mod unresolved_require_test;
mod unused_test;

use std::str::FromStr;
use std::sync::Arc;

use lsp_types::Uri;

use crate::VirtualWorkspace;
use crate::config::EmmyrcLuaVersion;
use crate::{DiagnosticCode, EmmyLuaAnalysis, Emmyrc, SemanticDatabase, SemanticModel};

use super::{CheckConfig, check_file, checker::Diagnostic};

/// Run all checks on a single source file and return diagnostics. No std is loaded: `string`,
/// `math`, `("s"):gsub` and the rest type as nothing, so a std-dependent call passes whatever it
/// is given. Such a test needs `check_source_with_std`.
pub(crate) fn check_source(source: &str) -> Vec<Diagnostic> {
    check_source_with_emmyrc(source, Emmyrc::default())
}

/// Run all checks on a single source file with a custom emmyrc and return diagnostics.
pub(crate) fn check_source_with_emmyrc(source: &str, emmyrc: Emmyrc) -> Vec<Diagnostic> {
    let emmyrc = Arc::new(emmyrc);
    let mut db = SemanticDatabase::new();
    db.update_config(emmyrc.clone());
    let uri = Uri::from_str("file:///C:/ws/test.lua").expect("uri");
    let fid = db.set_file_content(&uri, Some(source.to_string()));
    db.update_main_root(std::path::PathBuf::from("C:/ws"));
    let model = SemanticModel::new(&db, fid);
    let config = Arc::new(CheckConfig::new(&emmyrc));
    check_file(&model, config)
}

/// `check_source` with the std library loaded, as `emmylua_check` loads it: the helper for a
/// test whose source calls std (the first #76 gsub test passed on the bug under `check_source`).
pub(crate) fn check_source_with_std(source: &str) -> Vec<Diagnostic> {
    let mut ws = VirtualWorkspace::new_with_init_std_lib();
    let fid = ws.def(source);
    let config = Arc::new(CheckConfig::new(&ws.analysis.get_emmyrc()));
    check_file(&ws.analysis.semantic_model(fid), config)
}

/// Run all checks on the last of several files, the others being the rest of its workspace.
pub(crate) fn check_last_file(sources: &[&str]) -> Vec<Diagnostic> {
    let emmyrc = Arc::new(Emmyrc::default());
    let mut db = SemanticDatabase::new();
    db.update_config(emmyrc.clone());
    let mut last = None;
    for (index, source) in sources.iter().enumerate() {
        let uri = Uri::from_str(&format!("file:///C:/ws/test{index}.lua")).expect("uri");
        last = Some(db.set_file_content(&uri, Some(source.to_string())));
    }
    db.update_main_root(std::path::PathBuf::from("C:/ws"));
    let model = SemanticModel::new(&db, last.expect("a file"));
    check_file(&model, Arc::new(CheckConfig::new(&emmyrc)))
}

/// Each `(source, clean)` case: whether `prefix + source` has no `code` diagnostic, as claimed.
/// Lists every wrong case.
#[cfg(test)]
pub(crate) fn assert_clean_cases(code: DiagnosticCode, prefix: &str, cases: &[(&str, bool)]) {
    let wrong: Vec<_> = cases
        .iter()
        .filter(|(src, clean)| {
            VirtualWorkspace::new().has_no_diagnostic(code, &format!("{prefix}{src}")) != *clean
        })
        .collect();
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// Count diagnostics for the specified code.
pub(crate) fn count_by_code(diagnostics: &[Diagnostic], code: DiagnosticCode) -> usize {
    diagnostics.iter().filter(|d| d.code == code).count()
}

/// The message of each diagnostic of `code`, in report order: what a check says.
pub(crate) fn messages_by_code(diagnostics: &[Diagnostic], code: DiagnosticCode) -> Vec<&str> {
    diagnostics
        .iter()
        .filter(|d| d.code == code)
        .map(|d| d.message.as_str())
        .collect()
}

/// The source text each diagnostic of `code` covers, in report order: where a check points.
pub(crate) fn texts_by_code<'a>(
    source: &'a str,
    diagnostics: &[Diagnostic],
    code: DiagnosticCode,
) -> Vec<&'a str> {
    diagnostics
        .iter()
        .filter(|d| d.code == code)
        .map(|d| &source[d.range])
        .collect()
}

/// End-to-end: EmmyLuaAnalysis::diagnose_file_with_config → lsp Diagnostic (range/code/severity).
#[test]
fn test_diagnose_semantic_end_to_end() {
    let mut analysis = EmmyLuaAnalysis::new();
    let uri = Uri::from_str("file:///C:/ws/test.lua").expect("uri");
    let source = "local x = undefined_global\nlocal y = x + 1";
    let fid = analysis
        .update_file_by_uri(&uri, Some(source.to_string()))
        .expect("file id");

    let emmyrc = analysis.get_emmyrc();
    let config = Arc::new(CheckConfig::new(&emmyrc));
    let diagnostics = analysis
        .diagnose_file_with_config(fid, config)
        .expect("diagnostics");

    // undefined_global → code + range points at the name.
    let undefined: Vec<_> = diagnostics
        .iter()
        .filter(|d| {
            matches!(
                &d.code,
                Some(lsp_types::NumberOrString::String(code))
                    if code == DiagnosticCode::UndefinedGlobal.get_name()
            )
        })
        .collect();
    assert_eq!(undefined.len(), 1, "diagnostics: {:?}", diagnostics);
    let diagnostic = undefined[0];
    assert_eq!(diagnostic.source.as_deref(), Some("EmmyLua"));
    assert!(diagnostic.severity.is_some());
    // Line 1 (0-based) `undefined_global` starts at col 10 (`local x = ` is 10 chars).
    assert_eq!(diagnostic.range.start.line, 0);
    assert_eq!(diagnostic.range.start.character, 10);
}

/// The trap `check_source_with_std` exists for: without std, a std call checks against nothing.
#[test]
fn test_check_source_with_std_types_std_calls() {
    let source = r#"local n = math.floor("x")"#;
    let bare = check_source(source);
    assert_eq!(
        count_by_code(&bare, DiagnosticCode::ParamTypeMismatch),
        0,
        "check_source loads std now: reword its doc and this test. {bare:#?}"
    );
    let diags = check_source_with_std(source);
    assert_eq!(
        texts_by_code(source, &diags, DiagnosticCode::ParamTypeMismatch),
        vec![r#""x""#],
        "{diags:#?}"
    );
    // #76's shape: std's `repl` is what makes a two-capture callback fit or not
    let gsub = r#"local r = ("ab"):gsub("(a)(b)", function(x, y) return x .. y end)"#;
    let diags = check_source_with_std(gsub);
    assert_eq!(
        texts_by_code(gsub, &diags, DiagnosticCode::RedundantParameter),
        Vec::<&str>::new(),
        "{diags:#?}"
    );
}

#[test]
fn test_check_config_default_enable_rules() {
    // Default-enabled codes are enabled in the default config.
    let config = CheckConfig::new(&Emmyrc::default());
    assert!(config.is_code_enabled(&DiagnosticCode::SyntaxError));
    assert!(config.is_code_enabled(&DiagnosticCode::UndefinedGlobal));
    // Default-disabled codes (UnknownDocTag, etc.) must not be reported.
    assert!(!config.is_code_enabled(&DiagnosticCode::UnknownDocTag));
    assert!(!config.is_code_enabled(&DiagnosticCode::IncompleteSignatureDoc));
    assert!(!config.is_code_enabled(&DiagnosticCode::NonLiteralExpressionsInAssert));
    // Lua 5.5+ enables IterVariableReassign by default; Lua 5.4 disables it.
    assert!(config.is_code_enabled(&DiagnosticCode::IterVariableReassign));
    let mut emmyrc54 = Emmyrc::default();
    emmyrc54.runtime.version = EmmyrcLuaVersion::Lua54;
    let config54 = CheckConfig::new(&emmyrc54);
    assert!(!config54.is_code_enabled(&DiagnosticCode::IterVariableReassign));
    // Explicit disable/enable overrides the default.
    let mut emmyrc = Emmyrc::default();
    emmyrc.diagnostics.disable.push(DiagnosticCode::SyntaxError);
    emmyrc
        .diagnostics
        .enables
        .push(DiagnosticCode::UnknownDocTag);
    let config = CheckConfig::new(&emmyrc);
    assert!(!config.is_code_enabled(&DiagnosticCode::SyntaxError));
    assert!(config.is_code_enabled(&DiagnosticCode::UnknownDocTag));
}
