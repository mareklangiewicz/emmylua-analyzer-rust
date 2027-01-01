#[cfg(test)]
mod test {
    use crate::{DiagnosticCode, EmmyrcLuaVersion, FileId, LuaType, VirtualWorkspace};
    use emmylua_parser::{LuaAstNode, LuaAstToken, LuaIndexExpr, LuaLocalName, LuaNameExpr};
    use ntest::timeout;

    const STACKED_TYPE_GUARDS: usize = 180;
    const MAXWELLHOME_ARRAY_VALUES: usize = 2048;
    const ISSUE_1100_HIGHLIGHT_GROUPS: usize = 2048;
    const REPEATED_SELF_ASSIGNMENT_STEPS: usize = 512;
    const REPEATED_SELF_ASSIGNMENT_VARIANT_STEPS: usize = 128;

    #[test]
    fn test_field_reads_follow_long_chains_of_parallel_assignments() {
        for (assignment, expected) in [
            ("value.a, value.b = value.b, value.a\n", 1),
            ("value.a, value.b = value.a + 1, value.b + 1\n", 515),
        ] {
            let mut source = String::from("local value = {a = 1, b = 2}\n");
            source.push_str(&assignment.repeat(513));
            source.push_str("return value.b\n");

            let mut ws = VirtualWorkspace::new();
            let file = ws.def(&source);
            let model = ws.analysis.semantic_model(file);
            let chunk = model.chunk().expect("chunk");
            let read = chunk
                .descendants::<LuaIndexExpr>()
                .last()
                .expect("field read");

            // Ask for the last read first, as hover does without a preceding check.
            assert_eq!(
                model.type_of_expr_at(read.get_syntax_id(), read.get_position()),
                LuaType::IntegerConst(expected),
                "{assignment}"
            );
        }
    }

    #[test]
    fn test_inline_as_does_not_apply_named_cast_to_initializers() {
        let mut ws = VirtualWorkspace::new_with_init_std_lib();
        let file = ws.def(
            r#"
            ---@param value string
            local function consume(value) print(value) end
            ---@param count number
            ---@param text string
            local function run(count, text)
                ---@cast count integer
                local copy = text
                consume(copy)
                print(count)
            end
            run(1, 'text')
            "#,
        );
        assert_eq!(last_name_expr_type(&ws, file, "copy"), LuaType::String);
        assert_eq!(last_name_expr_type(&ws, file, "count"), LuaType::Integer);
        let diagnostics = ws
            .analysis
            .diagnose_file(file, tokio_util::sync::CancellationToken::new())
            .unwrap();
        assert!(diagnostics.is_empty(), "{diagnostics:#?}");
    }

    #[test]
    fn test_inline_as_does_not_apply_named_cast_to_table_fields() {
        let mut ws = VirtualWorkspace::new_with_init_std_lib();
        let file = ws.def(
            r#"
            ---@param value string
            local function consume(value) print(value) end
            ---@param count number
            ---@param text string
            local function run(count, text)
                ---@cast count integer
                local state = { text = text }
                local copy = state.text
                consume(copy)
            end
            run(1, 'text')
            "#,
        );
        assert_eq!(last_name_expr_type(&ws, file, "copy"), LuaType::String);
        let diagnostics = ws
            .analysis
            .diagnose_file(file, tokio_util::sync::CancellationToken::new())
            .unwrap();
        assert!(diagnostics.is_empty(), "{diagnostics:#?}");
    }

    #[test]
    fn test_inline_as_does_not_cast_later_call() {
        let mut ws = VirtualWorkspace::new_with_init_std_lib();
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::CallNonCallable,
            r#"
            local function run()
                local value = 1 --[[@as integer]]
                print(value)
            end
            run()
            "#,
        ));
    }

    #[test]
    fn test_inline_as_preserves_cast_and_unrelated_types() {
        let mut ws = VirtualWorkspace::new_with_init_std_lib();
        let file = ws.def(
            r#"
            ---@param source unknown
            local function run(source)
                local value = source --[[@as integer]]
                local text = tostring(value)
                print(text, source)
            end
            run('input')
            "#,
        );
        assert_eq!(last_name_expr_type(&ws, file, "value"), LuaType::Integer);
        assert_eq!(last_name_expr_type(&ws, file, "text"), LuaType::String);
        assert_eq!(last_name_expr_type(&ws, file, "source"), LuaType::Unknown);
    }

    #[test]
    fn test_inline_as_assignment_cast_stays_with_last_value() {
        let mut ws = VirtualWorkspace::new_with_init_std_lib();
        let file = ws.def(
            r#"
            ---@class InlineCastValue
            ---@field count integer
            local first, second, object
            first, second = 'text', {} --[[@as InlineCastValue]]
            do
                object = {} --[[@as InlineCastValue]]
                print(object.count)
            end
            print(first, second, object)
            "#,
        );
        assert_eq!(last_name_expr_type(&ws, file, "first"), ws.ty("'text'"));
        assert_eq!(
            last_name_expr_type(&ws, file, "second"),
            ws.ty("InlineCastValue")
        );
        assert_eq!(
            last_name_expr_type(&ws, file, "object"),
            ws.ty("InlineCastValue")
        );
    }

    #[test]
    fn test_inline_as_member_assignment_preserves_unrelated_members() {
        let mut ws = VirtualWorkspace::new_with_init_std_lib();
        let file = ws.def(
            r#"
            ---@class InlineCastMember
            ---@field count integer
            local state = { text = 'text' }
            state.object = {} --[[@as InlineCastMember]]
            local object = state.object
            local text = state.text
            local count = state.text --[[@as integer]]
            print(object, text, count)
            "#,
        );
        assert_eq!(
            last_name_expr_type(&ws, file, "object"),
            ws.ty("InlineCastMember")
        );
        assert_eq!(last_name_expr_type(&ws, file, "text"), ws.ty("'text'"));
        assert_eq!(last_name_expr_type(&ws, file, "count"), LuaType::Integer);
    }

    #[test]
    fn test_inline_as_preserves_initializer_expression_casts() {
        let mut ws = VirtualWorkspace::new();
        for expression in ["'input'", "(true)", "function() end", "{}", "1 + 2"] {
            assert_eq!(
                ws.expr_ty(&format!("{expression} --[[@as integer]]")),
                LuaType::Integer,
                "{expression}",
            );
        }
    }

    #[test]
    fn test_inline_as_on_a_binary_operand_types_the_local() {
        let mut ws = VirtualWorkspace::new();
        // The local's own type reads the operand's cast, as the expression's flow query does.
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::ParamTypeMismatch,
            r#"
            ---@param n integer
            local function take(n) end
            ---@param maybe integer?
            ---@param delta integer
            local function f(maybe, delta)
                local l = maybe --[[@as integer]] + delta
                local r = delta + maybe --[[@as integer]]
                take(l)
                take(r)
            end
            return f
            "#
        ));
    }

    /// `ctx.current = ctx.root` copies the value `ctx.root` holds at the write, as a local's
    /// assignment does, not the field's declared `B?` (luagnd onest.lua, after the fcc04166 merge).
    #[test]
    fn test_member_copied_from_a_written_member_keeps_the_written_value() {
        let mut ws = VirtualWorkspace::new();
        for body in [
            "ctx.root = {}\n  ctx.current = ctx.root\n  take(ctx.current)",
            "ctx.root = {}\n  while not ctx.root.ended do\n    ctx.current = ctx.root\n    take(ctx.current)\n  end",
        ] {
            assert!(
                ws.has_no_diagnostic(
                    DiagnosticCode::ParamTypeMismatch,
                    &format!(
                        "---@class B\n---@field ended? boolean\n\n---@class C\n---@field root? B\n---@field current? B\n\n---@param b B\nlocal function take(b) end\n\n---@param ctx C\nlocal function f(ctx)\n  {body}\nend\nreturn {{ f, take }}\n"
                    ),
                ),
                "{body}"
            );
        }
    }

    /// `---@type { panel: Note? }` + `M.state = { panel = nil }`: the annotation is the table's
    /// shape, so `M.state.panel` reads `Note?`, not the literal's `nil` (myhypr hud.lua).
    #[test]
    fn test_annotated_member_table_literal_reads_as_its_annotation() {
        let mut ws = VirtualWorkspace::new();
        let code = |body: &str| {
            format!(
                "---@class Note\n---@field id integer\n\nlocal M = {{}}\n\n---@type {{ panel: Note?, text: string? }}\nM.state = {{ panel = nil, text = nil }}\n\n{body}\nreturn M\n"
            )
        };
        for body in [
            "function M.hide()\n  local panel = M.state.panel\n  if panel then print(panel.id) end\nend",
            "function M.hide()\n  local panel = M.state.panel\n  if panel then print(panel.id) end\n  M.state.panel = nil\nend",
            "function M.hide()\n  local panel = M.state.panel\n  if panel then print(panel.id) end\nend\n---@param n Note\nfunction M.show(n)\n  M.state.panel = n\nend",
        ] {
            assert!(
                ws.has_no_diagnostic(DiagnosticCode::UnnecessaryIf, &code(body)),
                "{body}"
            );
        }
        // A nullable annotation does not make the written table nil (snacks image/terminal.lua).
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::NeedCheckNil,
            "---@class Env\n---@field name string\n\nlocal M = {}\nM.env = nil ---@type Env?\n\nfunction M.get()\n  M.env = { name = 'a' }\n  M.env.name = M.env.name .. 'b'\n  return M.env\nend\nreturn M\n"
        ));
        // The annotation still checks the literal written to it.
        assert!(!ws.has_no_diagnostic(
            DiagnosticCode::AssignTypeMismatch,
            "local M = {}\n---@type { n: integer }\nM.state = { n = 'x' }\nreturn M\n"
        ));
    }

    /// `---@cast t T` replaces what `t` holds, so a read of `t[1]` after it is `T`'s field, as
    /// after `t = value`, even when a later write to `t[1]` sends the read through the member
    /// walk (#114, neovim lsp/util.lua:795).
    #[test]
    fn test_member_read_after_a_cast_of_its_owner_reads_the_cast_type() {
        let mut ws = VirtualWorkspace::new();
        let code = "---@alias uinteger integer\n---@param offset integer\nlocal function take(offset) end\n---@param label string|[uinteger, uinteger]\n---@param n integer\nlocal function f(label, n)\n  local active_offset ---@type [integer, integer]?\n  if type(label) == 'table' then\n    active_offset = label\n  end\n  if active_offset then\n    ---@cast active_offset [integer, integer]\n    if n ~= 0 then\n      active_offset[1] = active_offset[1] + n\n    end\n    take(active_offset[1])\n  end\nend\nreturn f\n";
        assert!(ws.has_no_diagnostic(DiagnosticCode::AssignTypeMismatch, code));
        assert!(ws.has_no_diagnostic(DiagnosticCode::ParamTypeMismatch, code));
        // A cast narrows the owner; it does not replace the object, so a member written before it
        // keeps its value: `depth` stays `number`, not the class's `depth?` (snacks layout.lua:93).
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::NeedCheckNil,
            "---@class Win\n---@field depth? number\n\n---@class Box: Win\n---@field box string\n\n---@param box Win|Box\n---@param parent? Win\nlocal function update(box, parent)\n  box.depth = (parent and (parent.depth or 0) + 1) or 0\n  if box.box then\n    ---@cast box Box\n    local z = 50 + box.depth\n    box.depth = z\n  end\nend\nreturn update\n"
        ));
        // Two optional fields that share only their `nil` do not narrow to `nil`: the cast's field
        // is read, and its guard leaves the function (conform.nvim init.lua:777).
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::CallNonCallable,
            "---@class (exact) JobCfg\n---@field condition? fun(self: JobCfg, ctx: table): boolean\n---@class (exact) LuaCfg\n---@field condition? fun(self: LuaCfg, ctx: table): boolean\n---@alias Cfg JobCfg|LuaCfg\n\nlocal M = {}\n---@return nil|Cfg\nM.get = function(name)\n  local config = M.get(name)\n  if config.format then\n    ---@cast config LuaCfg\n    if config.condition and not config:condition({}) then\n      return nil\n    end\n  end\nend\nreturn M\n"
        ));
    }

    /// A write on a branch that returned does not reach a read after the branch: `ctx.current`
    /// there reads its declared `Br`, not the `{ arms = {} }` literal (#49, luagnd onest.lua:174).
    #[test]
    fn test_member_written_on_a_returned_branch_reads_declared_after_it() {
        let mut ws = VirtualWorkspace::new();
        let code = |write: &str, after: &str| {
            format!(
                "---@class Br\n---@field arms table<string, Br>\n---@field ended? boolean\n\n---@class Ctx\n---@field current? Br\n\nlocal ctx = {{}} --[[@as Ctx]]\n\n---@param name string\nlocal function run(name)\n  if ctx.current == nil then\n    {write}\n    return\n  end\n  {after}\nend\nreturn run\n"
            )
        };
        // The onest.lua shape: the field read through the member is optional, so the `if` is not.
        for write in [
            "ctx.current = { arms = {} }",
            "ctx.current = { arms = {} }\n    ctx.current = nil",
        ] {
            assert!(
                ws.has_no_diagnostic(
                    DiagnosticCode::UnnecessaryIf,
                    &code(write, "local arm = ctx.current.arms[name] or { arms = {} }\n  if arm.ended then return end"),
                ),
                "{write}"
            );
        }
        // The read after the branch is the declared `Br`.
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::AssignTypeMismatch,
            &code(
                "ctx.current = { arms = {} }",
                "---@type Br\n  local c = ctx.current"
            ),
        ));
        // The root: `x.k == lit` false drops a component only when its `k` can be nothing but
        // `lit`. A `"a"|"b"` field keeps its owner past `if k.kind == "a" then return end`.
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::UnnecessaryIf,
            "---@class K\n---@field kind \"a\"|\"b\"\n---@field n? integer\n\n---@param k K\nlocal function f(k)\n  if k.kind == \"a\" then return end\n  if k.n then print(k.n) end\nend\nreturn f\n"
        ));
    }

    #[test]
    fn test_numeric_for_variable_is_an_integer_unless_start_or_step_is_a_float() {
        let mut ws = VirtualWorkspace::new();
        let code = |header: &str, body: &str| {
            format!(
                "---@param n integer\nlocal function take(n) end\n---@param a integer\n---@param x number\n---@param s -1|1\n---@param o -1|1|nil\nlocal function f(a, x, s, o)\n  if o then\n  for i = {header} do\n    {body}\n  end\n  end\nend\nreturn f"
            )
        };
        // Lua 5.3+: an integer loop when the start and the step are; the limit does not matter.
        // Only a float makes it `number`: a union of integers, or a start or step of no numeric
        // type (an unresolved global, `#` of one), keeps `integer`.
        for (header, integer) in [
            ("a, 10", true),
            ("1, x", true),
            ("a, 10, -1", true),
            ("a + s, 10, s", true),
            ("a, 10, o", true),
            ("unresolved_global, 10", true),
            ("#(unresolved_global or {}), 1, -1", true),
            ("1.5, 3", false),
            ("1, 3, x", false),
        ] {
            assert!(
                !ws.has_no_diagnostic(
                    DiagnosticCode::AssignTypeMismatch,
                    &code(header, "---@type boolean\n    local _ = i")
                ),
                "{header}: the loop variable is typed"
            );
            assert_eq!(
                ws.has_no_diagnostic(DiagnosticCode::ParamTypeMismatch, &code(header, "take(i)")),
                integer,
                "{header}"
            );
        }
    }

    #[test]
    fn test_inline_as_call_assignment_keeps_the_cast_result() {
        let mut ws = VirtualWorkspace::new_with_init_std_lib();
        let file = ws.def(
            r#"
            ---@class InlineCastOptions
            ---@field count integer
            local _InlineCastOptions = {}
            ---@param value unknown
            ---@return unknown
            local function identity(value) return value end
            ---@param options? InlineCastOptions
            local function run(options)
                options = identity(options) --[[@as InlineCastOptions]]
                print(options.count)
            end
            run()
            "#,
        );
        assert_eq!(
            last_name_expr_type(&ws, file, "options"),
            ws.ty("InlineCastOptions")
        );
        let diagnostics = ws
            .analysis
            .diagnose_file(file, tokio_util::sync::CancellationToken::new())
            .unwrap();
        assert!(diagnostics.is_empty(), "{diagnostics:#?}");
    }

    #[test]
    fn test_inline_as_does_not_cast_call_parts_or_other_arguments() {
        let mut ws = VirtualWorkspace::new_with_init_std_lib();
        let file = ws.def(
            r#"
            ---@param value unknown
            ---@return unknown
            local function identity(value) return value end
            ---@param value integer
            ---@param text string
            local function consume(value, text) print(value, text) end
            local value = identity('input') --[[@as integer]]
            consume(value, 'text')
            consume(identity('input') --[[@as integer]], 'text')
            print(value)
            "#,
        );
        assert_eq!(last_name_expr_type(&ws, file, "value"), LuaType::Integer);
        let diagnostics = ws
            .analysis
            .diagnose_file(file, tokio_util::sync::CancellationToken::new())
            .unwrap();
        assert!(diagnostics.is_empty(), "{diagnostics:#?}");
    }

    #[test]
    fn test_inline_as_keeps_invalid_call_and_argument_diagnostics() {
        let mut ws = VirtualWorkspace::new_with_init_std_lib();
        let file = ws.def(
            r#"
            ---@param value string
            local function consume(value) print(value) end
            local function run()
                local value = 'input' --[[@as integer]]
                value()
                consume(value)
            end
            run()
            "#,
        );
        let mut diagnostics = ws
            .analysis
            .diagnose_file(file, tokio_util::sync::CancellationToken::new())
            .unwrap();
        diagnostics.sort_by_key(|diagnostic| diagnostic.range.start);
        let codes: Vec<_> = diagnostics
            .iter()
            .map(|diagnostic| diagnostic.code.clone())
            .collect();
        assert_eq!(
            codes,
            vec![
                Some(lsp_types::NumberOrString::String(
                    "call-non-callable".into()
                )),
                Some(lsp_types::NumberOrString::String(
                    "param-type-mismatch".into()
                )),
            ],
            "{diagnostics:#?}"
        );
    }

    fn last_name_expr_type(ws: &VirtualWorkspace, file_id: FileId, name: &str) -> LuaType {
        let semantic_model = ws.analysis.semantic_model(file_id);
        let chunk = semantic_model.chunk().expect("chunk must exist");
        let name_expr = chunk
            .descendants::<LuaNameExpr>()
            .filter(|name_expr| {
                name_expr
                    .get_name_token()
                    .is_some_and(|token| token.get_name_text() == name)
            })
            .last()
            .expect("name expr must exist");

        semantic_model
            .semantic_info(name_expr.syntax().clone().into())
            .expect("name expr semantic info must exist")
            .typ
    }

    #[test]
    fn test_closure_return() {
        let mut ws = VirtualWorkspace::new_with_init_std_lib();

        ws.def(
            r#"
        --- @generic T, U
        --- @param arr T[]
        --- @param op fun(item: T, index: integer): U
        --- @return U[]
        function map(arr, op)
        end
        "#,
        );

        let ty = ws.expr_ty(
            r#"
        map({ 1, 2, 3 }, function(item, i)
            return tostring(item)
        end)
        "#,
        );
        let expected = ws.ty("string[]");
        assert_eq!(ty, expected);
    }

    #[test]
    fn test_issue_140_1() {
        let mut ws = VirtualWorkspace::new_with_init_std_lib();

        // The `---@type (Object| T)?` annotation wins over the `---@class T` binding, so the
        // declaration is really `Object|T|nil`. The truthy guard only removes `nil`:
        // classes are tables and always truthy, so `Object` must stay.
        ws.def(
            r#"
        ---@class Object

        ---@class T
        local inject2class ---@type (Object| T)?
        if jsonClass then
            if inject2class then
                A = inject2class
            end
        end
        "#,
        );

        let ty = ws.expr_ty("A");
        let type_desc = ws.humanize_type(ty);
        assert_eq!(type_desc, "(Object|T)");

        // Same declaration read without the truthy guard: the annotation's nil is still there,
        // which is what the guard above removed.
        ws.def(
            r#"
        ---@class Object

        ---@class T
        local inject2class ---@type (Object| T)?
        B = inject2class
        "#,
        );

        let unguarded = ws.expr_ty("B");
        assert_eq!(ws.humanize_type(unguarded), "(Object|T)?");
    }

    #[test]
    fn test_issue_140_2() {
        let mut ws = VirtualWorkspace::new();

        assert!(ws.has_no_diagnostic(
            DiagnosticCode::NeedCheckNil,
            r#"
        local msgBody ---@type { _hgQuiteMsg : 1 }?
        if not msgBody or not msgBody._hgQuiteMsg then
        end
        "#
        ));
    }

    #[test]
    fn test_issue_140_3() {
        let mut ws = VirtualWorkspace::new();

        assert!(ws.has_no_diagnostic(
            DiagnosticCode::NeedCheckNil,
            r#"
        local SELF ---@type unknown
        if SELF ~= nil then
            SELF:OnDestroy()
        end
        "#
        ));
    }

    #[test]
    fn test_issue_107() {
        let mut ws = VirtualWorkspace::new();
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::NeedCheckNil,
            r#"
        ---@type {bar?: fun():string}
        local props
        if props.bar then
            local foo = props.bar()
        end

        if type(props.bar) == 'function' then
            local foo = props.bar()
        end

        local foo = props.bar and props.bar() or nil
        "#
        ));
    }

    /// `type(t.x) == 'name'` narrows the member `t.x` as `type(x) == 'name'` narrows a local:
    /// both branches, `==` and `~=`.
    #[test]
    fn test_type_guard_narrows_a_member() {
        let mut ws = VirtualWorkspace::new();
        ws.def(
            r#"
            ---@class P
            ---@field bar? fun(): string
            ---@field s string|integer
            ---@type P
            local p
            if type(p.bar) == 'function' then fn = p.bar end
            if type(p.s) ~= 'string' then not_str = p.s else str = p.s end
        "#,
        );
        assert_eq!(ws.expr_ty("fn"), ws.ty("fun(): string"));
        assert_eq!(ws.expr_ty("not_str"), LuaType::Integer);
        assert_eq!(ws.expr_ty("str"), LuaType::String);
    }

    /// `type(x) ~= 'name'` drops an alias of that kind as it drops the type written inline (#130);
    /// `==` keeps it under its name.
    #[test]
    fn test_type_guard_negative_branch_drops_an_alias() {
        let mut ws = VirtualWorkspace::new();
        ws.def(
            r#"
            ---@alias Fn fun(path: string): string?
            ---@alias FnTwice Fn
            ---@alias Tbl { a: integer }
            ---@alias Mixed Fn|integer
            ---@alias Loose any
            ---@param inline string|fun(path: string): string?
            ---@param fn string|Fn
            ---@param twice string|FnTwice
            ---@param tbl string|Tbl
            ---@param mixed string|Mixed
            ---@param other string|Tbl
            ---@param loose Loose
            local function f(inline, fn, twice, tbl, mixed, other, loose)
                if type(inline) ~= 'function' then r_inline = inline end
                if type(fn) ~= 'function' then r_fn = fn end
                if type(fn) == 'function' then r_kept = fn end
                if type(twice) ~= 'function' then r_twice = twice end
                if type(tbl) ~= 'table' then r_tbl = tbl end
                if type(mixed) ~= 'function' then r_mixed = mixed end
                if type(other) ~= 'function' then r_other = other end
                if type(loose) ~= 'function' then r_loose = loose end
                r_or = type(fn) ~= 'function' and fn or 1
            end
        "#,
        );
        let got: Vec<String> = [
            "r_inline", "r_fn", "r_kept", "r_twice", "r_tbl", "r_mixed", "r_other", "r_loose",
            "r_or",
        ]
        .iter()
        .map(|name| {
            let ty = ws.expr_ty(name);
            format!("{name}: {}", ws.humanize_type(ty))
        })
        .collect();
        assert_eq!(
            got,
            [
                "r_inline: string",
                "r_fn: string",
                "r_kept: Fn",
                "r_twice: string",
                "r_tbl: string",
                "r_mixed: (string|integer)",
                "r_other: ({ a: integer }|string)",
                "r_loose: any",
                "r_or: (string|1)",
            ]
        );
    }

    /// A field without a member declaration (an object type's) is guarded by its access path:
    /// `type(o.bar) == 'function'` proves it non-nil there, as `o.bar ~= nil` does.
    #[test]
    fn test_type_guard_proves_an_access_path_non_nil() {
        let mut ws = VirtualWorkspace::new();
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::NeedCheckNil,
            r#"
            ---@type { bar: (fun(): string)? }
            local o
            if type(o.bar) == 'function' then
                local s = o.bar()
            end
            if type(o.bar) ~= 'nil' then
                local s = o.bar()
            end
        "#
        ));
        assert!(!ws.has_no_diagnostic(
            DiagnosticCode::NeedCheckNil,
            r#"
            ---@type { bar: (fun(): string)? }
            local o
            if type(o.bar) ~= 'function' then
                local s = o.bar()
            end
        "#
        ));
    }

    #[test]
    fn test_optional_callback_type_guards() {
        let mut ws = VirtualWorkspace::new();
        for (body, safe) in [
            (
                "if type(props.bar) == 'function' then props.bar() end",
                true,
            ),
            (
                "if 'function' == type(props.bar) then props.bar() end",
                true,
            ),
            ("if type(props.bar) ~= 'nil' then props.bar() end", true),
            (
                "if type(props.bar) ~= 'function' then return end; props.bar()",
                true,
            ),
            (
                "if type(props.bar) ~= 'function' then props.bar() end",
                false,
            ),
            ("if type(props.bar) == 'nil' then props.bar() end", false),
            (
                "local function type() return 'function' end; if type(props.bar) == 'function' then props.bar() end",
                false,
            ),
        ] {
            assert_eq!(
                ws.has_no_diagnostic(
                    DiagnosticCode::NeedCheckNil,
                    &format!(
                        r#"
                        ---@type {{bar?: fun():string}}
                        local props
                        {body}
                        "#
                    ),
                ),
                safe,
                "{body}"
            );
        }
    }

    #[test]
    fn test_optional_callback_type_guard_aliases_and_parentheses() {
        for (body, safe) in [
            (
                "if (type(props.bar)) == 'function' then props.bar() end",
                true,
            ),
            (
                "if (type)(props.bar) == ('function') then props.bar() end",
                true,
            ),
            (
                "local type = type; if type(props.bar) == 'function' then props.bar() end",
                true,
            ),
            (
                "local kind = type; if kind(props.bar) == 'function' then props.bar() end",
                true,
            ),
            (
                "local kind = type; function kind(_value) return 'function' end; if kind(props.bar) == 'function' then props.bar() end",
                false,
            ),
            (
                "local kind = type; if kind(props.bar) == 'function' then props.bar() end; function kind(_value) return 'function' end",
                true,
            ),
            (
                "local kind = type; local function replace() function kind(_value) return 'function' end end; replace(); if kind(props.bar) == 'function' then props.bar() end",
                false,
            ),
            (
                "local kind = type; if props.bar then function kind(_value) return 'function' end end; if kind(props.bar) == 'function' then props.bar() end",
                false,
            ),
            (
                "local kind = type; function kind(_value) return 'function' end; kind = type; if kind(props.bar) == 'function' then props.bar() end",
                true,
            ),
            (
                "local kind = type; if kind(props.bar) == 'function' then props.bar() end; kind = function() return 'function' end",
                true,
            ),
            (
                "local kind; kind = type; if kind(props.bar) == 'function' then props.bar() end",
                true,
            ),
            (
                "local kind = type; kind = kind; if kind(props.bar) == 'function' then props.bar() end",
                true,
            ),
            (
                "local kind; if props.bar then kind = type else kind = type end; if kind(props.bar) == 'function' then props.bar() end",
                true,
            ),
            (
                "local kind = type; if props.bar then kind = function() return 'function' end end; if kind(props.bar) == 'function' then props.bar() end",
                false,
            ),
            (
                "local kind = function() return 'function' end; if props.bar then kind = type end; if kind(props.bar) == 'function' then props.bar() end",
                false,
            ),
            (
                "local kind = type; local function replace() kind = function() return 'function' end end; replace(); if kind(props.bar) == 'function' then props.bar() end",
                false,
            ),
            (
                "local kind = type; local function check() if kind(props.bar) == 'function' then props.bar() end end; kind = function() return 'function' end; check()",
                false,
            ),
            (
                "local kind = type; for _ = 1, 2 do if kind(props.bar) == 'function' then props.bar() end; kind = function() return 'function' end end",
                false,
            ),
            (
                "local kind = type; while props do if kind(props.bar) == 'function' then props.bar() end; kind = function() return 'function' end end",
                false,
            ),
            (
                "local kind = type; kind = function() return 'function' end; if kind(props.bar) == 'function' then props.bar() end",
                false,
            ),
            (
                "local function type() return 'function' end; local kind = type; if kind(props.bar) == 'function' then props.bar() end",
                false,
            ),
        ] {
            let mut ws = VirtualWorkspace::new_with_init_std_lib();
            assert_eq!(
                ws.has_no_diagnostic(
                    DiagnosticCode::NeedCheckNil,
                    &format!("---@type {{bar?: fun():string}}\nlocal props\n{body}"),
                ),
                safe,
                "{body}"
            );
        }
    }

    #[test]
    fn test_stacked_same_var_truthiness_guards_build_semantic_model() {
        let mut ws = VirtualWorkspace::new();
        let repeated_guards = "if not value then return end\n".repeat(STACKED_TYPE_GUARDS);
        let block = format!(
            r#"
        local value ---@type string?

        {repeated_guards}
        after_guard = value
        "#,
        );

        ws.def(&block);
        assert_eq!(ws.expr_ty("after_guard"), ws.ty("string"));
    }

    #[test]
    fn test_stacked_same_var_call_type_guards_build_semantic_model() {
        let mut ws = VirtualWorkspace::new();
        let repeated_guards =
            "if not instance_of(value, 'string') then return end\n".repeat(STACKED_TYPE_GUARDS);
        let block = format!(
            r#"
        ---@generic T
        ---@param inst any
        ---@param type `T`
        ---@return TypeGuard<T>
        local function instance_of(inst, type)
            return true
        end

        local value ---@type string|integer|boolean

        {repeated_guards}
        after_guard = value
        "#,
        );

        ws.def(&block);
        assert_eq!(ws.expr_ty("after_guard"), ws.ty("string"));
    }

    #[test]
    fn test_stacked_local_call_alias_type_guards_build_semantic_model() {
        let mut ws = VirtualWorkspace::new();
        let repeated_guards = "if not pred(value) then return end\n".repeat(STACKED_TYPE_GUARDS);
        let block = format!(
            r#"
        ---@param v any
        ---@return TypeGuard<string>
        local function is_string(v)
            return true
        end

        local pred = is_string
        local value ---@type string|integer|boolean

        {repeated_guards}
        after_guard = value
        "#,
        );

        ws.def(&block);
        assert_eq!(ws.expr_ty("after_guard"), ws.ty("string"));
    }

    #[test]
    fn test_stacked_same_var_call_type_guard_eq_false_build_semantic_model() {
        let mut ws = VirtualWorkspace::new();
        let repeated_guards = "if instance_of(value, 'string') == false then return end\n"
            .repeat(STACKED_TYPE_GUARDS);
        let block = format!(
            r#"
        ---@generic T
        ---@param inst any
        ---@param type `T`
        ---@return TypeGuard<T>
        local function instance_of(inst, type)
            return true
        end

        local value ---@type string|integer|boolean

        {repeated_guards}
        after_guard = value
        "#,
        );

        ws.def(&block);
        assert_eq!(ws.expr_ty("after_guard"), ws.ty("string"));
    }

    #[test]
    fn test_flow_assigned_call_type_guard_prefix_keeps_narrowing() {
        let mut ws = VirtualWorkspace::new();
        ws.def(
            r#"
        ---@generic T
        ---@param inst any
        ---@param type `T`
        ---@return TypeGuard<T>
        local function instance_of(inst, type)
            return true
        end

        local guard
        guard = instance_of

        local value ---@type string|integer|boolean

        if guard(value, "string") then
            after_guard = value
        end
        "#,
        );

        assert_eq!(ws.expr_ty("after_guard"), ws.ty("string"));
    }

    #[test]
    fn test_condition_narrowed_call_type_guard_prefix_keeps_narrowing() {
        let mut ws = VirtualWorkspace::new();
        ws.def(
            r#"
        ---@param guard (fun(v: any): TypeGuard<string>)?
        ---@param value string|integer|boolean
        local function f(guard, value)
            if guard and guard(value) then
                after_guard = value
            end
        end
        "#,
        );

        assert_eq!(ws.expr_ty("after_guard"), ws.ty("string"));
    }

    #[test]
    fn test_plain_call_condition_keeps_inner_call_prefix_type() {
        let mut ws = VirtualWorkspace::new();
        let code = r#"
        local function a() end
        local function b() end

        b()
        if a() then
            b()
            inner = b
        end
        "#;
        ws.def(code);

        let ty = ws.expr_ty("inner");
        assert!(ty.is_function());

        let mut diag_ws = VirtualWorkspace::new();
        assert!(diag_ws.has_no_diagnostic(DiagnosticCode::CallNonCallable, code));
    }

    #[test]
    fn test_false_call_condition_keeps_inner_unrelated_type() {
        let mut ws = VirtualWorkspace::new();
        ws.def(
            r#"
        ---@return false
        local function always_false()
            return false
        end

        ---@type string
        local value = "ok"
        if always_false() then
            inner = value
        end
        "#,
        );

        assert_eq!(ws.expr_ty("inner"), ws.ty("string"));
    }

    #[test]
    fn test_true_call_condition_keeps_else_call_prefix_type() {
        let mut ws = VirtualWorkspace::new();
        let code = r#"
        ---@return true
        local function always_true()
            return true
        end

        local function b() end
        if always_true() then
        else
            b()
        end
        "#;

        assert!(ws.has_no_diagnostic(DiagnosticCode::CallNonCallable, code));
    }

    #[test]
    fn test_false_call_condition_assignment_does_not_contribute_to_merge() {
        let mut ws = VirtualWorkspace::new();
        ws.def(
            r#"
        ---@return false
        local function always_false()
            return false
        end

        local value = "before"
        if always_false() then
            value = 1
        end
        after = value
        "#,
        );

        let after = ws.expr_ty("after");
        assert_eq!(ws.humanize_type(after), "string");
    }

    #[test]
    fn test_false_call_condition_missing_field_assignment_does_not_contribute_to_merge() {
        let mut ws = VirtualWorkspace::new();
        ws.def(
            r#"
        ---@return false
        local function is_windows()
            return false
        end

        local command = "ls"
        local config = {}
        if is_windows() then
            command = config.windows_command
        end
        after = command
        "#,
        );

        let after = ws.expr_ty("after");
        assert_eq!(ws.humanize_type(after), "string");
    }

    #[test]
    fn test_reachable_assignment_over_never_value_contributes_to_merge() {
        let mut ws = VirtualWorkspace::new();
        ws.def(
            r#"
        ---@class NeverBox
        ---@field value never

        ---@return NeverBox
        local function make_box() end

        local value = make_box().value
        local cond ---@type boolean
        if cond then
            value = 1
        end
        after = value
        "#,
        );

        assert_eq!(ws.expr_ty("after"), LuaType::IntegerConst(1));
    }

    #[test]
    fn test_false_call_condition_tag_cast_does_not_contribute_to_merge() {
        let mut ws = VirtualWorkspace::new();
        ws.def(
            r#"
        ---@return false
        local function always_false()
            return false
        end

        local value = "before"
        if always_false() then
            ---@cast value integer
        end
        after = value
        "#,
        );

        let after = ws.expr_ty("after");
        assert_eq!(ws.humanize_type(after), r#""before""#);
    }

    #[test]
    fn test_false_call_condition_doc_assignment_does_not_contribute_to_merge() {
        let mut ws = VirtualWorkspace::new();
        ws.def(
            r#"
        ---@return false
        local function always_false()
            return false
        end

        local value = "before"
        if always_false() then
            ---@type integer
            value = 1
        end
        after = value
        "#,
        );

        assert_eq!(ws.expr_ty("after"), ws.ty("string"));
    }

    #[test]
    fn test_branch_join_keeps_union_when_only_one_side_narrows() {
        let mut ws = VirtualWorkspace::new();
        let block = r#"
        local cond ---@type boolean
        local value ---@type string|integer

        if cond then
            if type(value) ~= 'string' then
                return
            end
        end

        after_join = value
        "#;

        ws.def(&block);
        assert_eq!(ws.expr_ty("after_join"), ws.ty("string|integer"));
    }

    #[test]
    fn test_stacked_same_field_truthiness_guards_build_semantic_model() {
        let mut ws = VirtualWorkspace::new();
        let repeated_guards = "if not value.foo then return end\n".repeat(STACKED_TYPE_GUARDS);
        let block = format!(
            r#"
        ---@class HasFoo
        ---@field foo string

        ---@class NoFoo
        ---@field bar integer

        local value ---@type HasFoo|NoFoo

        {repeated_guards}
        after_guard = value
        "#,
        );

        ws.def(&block);
        assert_eq!(ws.expr_ty("after_guard"), ws.ty("HasFoo"));
    }

    #[test]
    fn test_stacked_return_cast_guards_build_semantic_model() {
        let mut ws = VirtualWorkspace::new();
        let repeated_guards =
            "if not is_player(creature) then return end\n".repeat(STACKED_TYPE_GUARDS);
        let block = format!(
            r#"
        ---@class Creature

        ---@class Player: Creature

        ---@class Monster: Creature

        ---@return boolean
        ---@return_cast creature Player else Monster
        local function is_player(creature)
            return true
        end

        local creature ---@type Creature

        {repeated_guards}
        after_guard = creature
        "#,
        );

        ws.def(&block);
        assert_eq!(ws.expr_ty("after_guard"), ws.ty("Player"));
    }

    #[test]
    fn test_stacked_return_cast_self_guards_build_semantic_model() {
        let mut ws = VirtualWorkspace::new();
        let repeated_guards =
            "if not creature:is_player() then return end\n".repeat(STACKED_TYPE_GUARDS);
        let block = format!(
            r#"
        ---@class Creature

        ---@class Player: Creature

        ---@class Monster: Creature
        local creature = {{}}

        ---@return boolean
        ---@return_cast self Player else Monster
        function creature:is_player()
            return true
        end

        {repeated_guards}
        after_guard = creature
        "#,
        );

        ws.def(&block);
        assert_eq!(ws.expr_ty("after_guard"), ws.ty("Player"));
    }

    #[cfg(feature = "slow-tests")]
    #[test]
    fn test_large_linear_assignment_file_builds_semantic_model() {
        let mut ws = VirtualWorkspace::new();
        let mut block = String::from(
            r#"
        local value ---@type integer
        value = 1

        "#,
        );

        for i in 0..2048 {
            block.push_str(&format!("local alias_{i} = value\n"));
            block.push_str(&format!("value = alias_{i}\n"));
        }
        block.push_str("after_assign = value\n");
        ws.def(&block);
        let after_assign = ws.expr_ty("after_assign");
        assert_eq!(ws.humanize_type(after_assign), "integer");
    }

    #[test]
    #[timeout(5000)]
    fn test_issue_1094_self_call_fallback_stress() {
        let mut ws = VirtualWorkspace::new();
        let repeated_calls = (2..=30)
            .map(|i| format!("if count == 0 then count = self:api{i}():api(code) end\n"))
            .collect::<String>();
        let block = format!(
            r#"
        function class(className, super)
        end

        local Test = class("Test")

        function Test:api1(code, isBind)
            local count = self:api():api(code)
            {repeated_calls}
            return count
        end
        "#
        );

        ws.def(&block);
    }

    #[test]
    #[timeout(5000)]
    fn test_issue_1100_repeated_table_field_index_reads_after_unrelated_conditions() {
        let mut ws = VirtualWorkspace::new();
        let repeated_groups = (0..ISSUE_1100_HIGHLIGHT_GROUPS)
            .map(|i| {
                format!(
                    "if enabled('group_{i}') then\n  hi('Group{i}', {{ fg = p.base0E, bg = p.base01, attr = nil, sp = nil }})\nend\n"
                )
            })
            .collect::<String>();
        let block = format!(
            r#"
        ---@type {{ base01: string, base0E: string }}
        local palette = {{ base01 = "a", base0E = "b" }}

        local function enabled(name)
            return name ~= ""
        end

        local function hi(group, args)
        end

        local p = palette
        {repeated_groups}
        result = p.base0E
        "#
        );

        ws.def(&block);
        assert_eq!(ws.expr_ty("result"), ws.ty("string"));
    }

    #[test]
    fn test_issue_1028_maxwellhome_like_large_array_builds_semantic_model() {
        let mut ws = VirtualWorkspace::new();
        let mut block = String::from(
            r#"
        ---@type integer
        local tile = ({
            layers = {
                {
                    data = {
        "#,
        );

        for i in 0..MAXWELLHOME_ARRAY_VALUES {
            block.push_str(&format!("                        {},\n", i % 3));
        }

        block.push_str(
            r#"
                    },
                },
            },
        }).layers[1].data[1024]
        "#,
        );

        let file_id = ws.def_file("maxwellhome.lua", &block);
        let semantic_model = ws.analysis.semantic_model(file_id);
        let local_name = ws.get_node::<LuaLocalName>(file_id);
        let token = local_name.get_name_token().expect("name token must exist");
        let info = semantic_model
            .semantic_info(token.syntax().clone().into())
            .expect("semantic info must exist");

        assert_eq!(ws.humanize_type(info.typ), "integer");
    }

    #[test]
    fn test_pending_replay_order_uses_type_guard_before_self_return_cast_lookup() {
        let mut ws = VirtualWorkspace::new();
        ws.def(
            r#"
        ---@class Player

        ---@class Monster

        local checker = {}

        ---@return boolean
        ---@return_cast self Player else Monster
        function checker:is_player()
            return true
        end

        local branch ---@type boolean
        local creature = branch and checker or false

        if type(creature) ~= "table" then
            return
        end

        if not creature:is_player() then
            return
        end

        after_guard = creature
        "#,
        );

        assert_eq!(ws.expr_ty("after_guard"), ws.ty("Player"));
    }

    #[test]
    fn test_decl_initializer_assert_after_forward_method_guard_keeps_value_type() {
        let mut ws = VirtualWorkspace::new_with_init_std_lib();
        let file_id = ws.def(
            r#"
        ---@class Foo
        local Foo = {}

        ---@type string?
        local nullable_string

        function Foo:main()
            assert(self:defined_later())

            local _v3 = assert(nullable_string)
        end

        ---@return boolean
        function Foo:defined_later()
            return false
        end
        "#,
        );

        let semantic_model = ws.analysis.semantic_model(file_id);
        let tree = semantic_model
            .syntax_tree_of(file_id)
            .expect("syntax tree must exist");
        let local_name = tree
            .get_chunk_node()
            .descendants::<LuaLocalName>()
            .find(|name| {
                name.get_name_token()
                    .is_some_and(|token| token.get_name_text() == "_v3")
            })
            .expect("_v3 local name must exist");
        let token = local_name.get_name_token().expect("_v3 token must exist");
        let info = semantic_model
            .semantic_info(token.syntax().clone().into())
            .expect("_v3 semantic info must exist");

        assert_eq!(ws.humanize_type(info.typ), "string");
    }

    #[test]
    fn test_pending_replay_order_with_three_guards_before_self_lookup() {
        let mut ws = VirtualWorkspace::new();
        ws.def(
            r#"
        ---@class PlayerA

        ---@class MonsterA

        ---@class PlayerB

        ---@class MonsterB

        local checker_a = {
            kind = "checker_a",
        }

        ---@return boolean
        ---@return_cast self PlayerA else MonsterA
        function checker_a:is_player()
            return true
        end

        local checker_b = {
            kind = "checker_b",
        }

        ---@return boolean
        ---@return_cast self PlayerB else MonsterB
        function checker_b:is_player()
            return true
        end

        local allow_false ---@type boolean
        local choose_a ---@type boolean
        local creature = allow_false and false or (choose_a and checker_a or checker_b)

        if type(creature) ~= "table" then
            return
        end

        if creature.kind ~= "checker_a" then
            return
        end

        if creature:is_player() == false then
            return
        end

        after_guard = creature
        "#,
        );

        assert_eq!(ws.expr_ty("after_guard"), ws.ty("PlayerA"));
    }

    #[test]
    fn test_return_cast_self_guard_uses_prior_narrowing_for_method_lookup() {
        let mut ws = VirtualWorkspace::new();
        ws.def(
            r#"
        ---@class Player

        ---@class Monster

        local checker = {
            kind = "checker",
        }

        ---@return boolean
        ---@return_cast self Player else Monster
        function checker:is_player()
            return true
        end

        local monster = {
            kind = "monster",
        }

        local branch ---@type boolean
        local creature = branch and checker or monster

        if creature.kind ~= "checker" then
            return
        end

        if not creature:is_player() then
            return
        end

        after_guard = creature
        "#,
        );

        assert_eq!(ws.expr_ty("after_guard"), ws.ty("Player"));
    }

    #[test]
    fn test_return_cast_self_guard_without_prior_method_lookup_narrowing_does_not_apply() {
        let mut ws = VirtualWorkspace::new();
        ws.def(
            r#"
        ---@class Player

        ---@class Monster

        local checker = {
            kind = "checker",
        }

        ---@return boolean
        ---@return_cast self Player else Monster
        function checker:is_player()
            return true
        end

        local monster = {
            kind = "monster",
        }

        local branch ---@type boolean
        local creature = branch and checker or monster
        before_guard = creature

        if not creature:is_player() then
            return
        end

        after_guard = creature
        "#,
        );

        assert_eq!(ws.expr_ty("after_guard"), ws.expr_ty("before_guard"));
    }

    #[test]
    fn test_return_cast_self_guard_with_multiple_method_candidates_uses_prior_narrowing() {
        let mut ws = VirtualWorkspace::new();
        ws.def(
            r#"
        ---@class PlayerA

        ---@class MonsterA

        ---@class PlayerB

        ---@class MonsterB

        local checker_a = {
            kind = "checker_a",
        }

        ---@return boolean
        ---@return_cast self PlayerA else MonsterA
        function checker_a:is_player()
            return true
        end

        local checker_b = {
            kind = "checker_b",
        }

        ---@return boolean
        ---@return_cast self PlayerB else MonsterB
        function checker_b:is_player()
            return true
        end

        local branch ---@type boolean
        local creature = branch and checker_a or checker_b

        if creature.kind ~= "checker_a" then
            return
        end

        if not creature:is_player() then
            return
        end

        after_guard = creature
        "#,
        );

        assert_eq!(ws.expr_ty("after_guard"), ws.ty("PlayerA"));
    }

    #[test]
    fn test_return_cast_self_guard_with_non_callable_member_uses_prior_narrowing() {
        let mut ws = VirtualWorkspace::new();
        ws.def(
            r#"
        ---@class Player

        ---@class Monster

        local checker = {
            kind = "checker",
        }

        ---@return boolean
        ---@return_cast self Player else Monster
        function checker:is_player()
            return true
        end

        local monster = {
            kind = "monster",
            is_player = false,
        }

        local branch ---@type boolean
        local creature = branch and checker or monster

        if creature.kind ~= "checker" then
            return
        end

        if not creature:is_player() then
            return
        end

        after_guard = creature
        "#,
        );

        assert_eq!(ws.expr_ty("after_guard"), ws.ty("Player"));
    }

    #[test]
    fn test_return_cast_self_guard_eq_false_uses_prior_narrowing_for_method_lookup() {
        let mut ws = VirtualWorkspace::new();
        ws.def(
            r#"
        ---@class Player

        ---@class Monster

        local checker = {
            kind = "checker",
        }

        ---@return boolean
        ---@return_cast self Player else Monster
        function checker:is_player()
            return true
        end

        local monster = {
            kind = "monster",
            is_player = false,
        }

        local branch ---@type boolean
        local creature = branch and checker or monster

        if creature.kind ~= "checker" then
            return
        end

        if creature:is_player() == false then
            return
        end

        after_guard = creature
        "#,
        );

        assert_eq!(ws.expr_ty("after_guard"), ws.ty("Player"));
    }

    #[test]
    fn test_issue_100() {
        let mut ws = VirtualWorkspace::new_with_init_std_lib();
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::NeedCheckNil,
            r#"
        local f = io.open('', 'wb')
        if not f then
            error("Could not open a file")
        end

        f:write('')
        "#
        ));
    }

    #[test]
    fn test_issue_93() {
        let mut ws = VirtualWorkspace::new_with_init_std_lib();
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::ParamTypeMismatch,
            r#"
        local text    --- @type string[]?
        if staged then
            local text1 --- @type string[]?
            text = text1
        else
            local text2 --- @type string[]?
            text = text2
        end

        if not text then
            return
        end

        --- @param _a string[]
        local function foo(_a) end

        foo(text)
        "#
        ));
    }

    #[test]
    fn test_null_function_field() {
        let mut ws = VirtualWorkspace::new_with_init_std_lib();
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::NeedCheckNil,
            r#"
        ---@class A
        ---@field aaa? fun(a: string)


        local c ---@type A

        if c.aaa then
            c.aaa("aaa")
        end
        "#
        ))
    }

    #[test]
    fn test_issue_162() {
        let mut ws = VirtualWorkspace::new();
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::ParamTypeMismatch,
            r#"
            --- @class Foo
            --- @field a? fun()

            --- @param _o Foo
            function bar(_o) end

            bar({})
            "#
        ));
    }

    #[test]
    fn test_redefine() {
        let mut ws = VirtualWorkspace::new();
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::UndefinedField,
            r#"
            ---@class AA
            ---@field b string

            local a = 1
            a = 1

            ---@type AA
            local a

            print(a.b)
            "#
        ));
    }

    #[test]
    fn test_issue_165() {
        let mut ws = VirtualWorkspace::new();

        assert!(ws.has_no_diagnostic(
            DiagnosticCode::NeedCheckNil,
            r#"
local a --- @type table?
if not a or #a == 0 then
    return
end

print(a.h)
            "#
        ));
    }

    #[test]
    fn test_issue_160() {
        let mut ws = VirtualWorkspace::new();

        assert!(ws.has_no_diagnostic(
            DiagnosticCode::NeedCheckNil,
            r#"
local a --- @type table?

if not a then
    assert(a)
end

print(a.field)
            "#
        ));
    }

    #[test]
    fn test_issue_210() {
        let mut ws = VirtualWorkspace::new();

        assert!(ws.has_no_diagnostic(
            DiagnosticCode::ParamTypeMismatch,
            r#"
        --- @class A
        --- @field b integer

        local a = {}

        --- @type A
        a = { b = 1 }

        --- @param _a A
        local function foo(_a) end

        foo(a)
        "#
        ));
    }

    #[test]
    fn test_doc_function_assignment_narrowing0() {
        let mut ws = VirtualWorkspace::new();

        let code = r#"
        local i --- @type integer|fun():string
        i = "str"
        A = i
        "#;

        ws.def(code);
        let a = ws.expr_ty("A");
        let a_desc = ws.humanize_type_detailed(a);
        assert_eq!(a_desc, "\"str\"");
    }

    #[test]
    fn test_doc_member_assignment_prefers_annotation_source() {
        let mut ws = VirtualWorkspace::new();

        let code = r#"
        local t = {}
        t.a = "hello"
        ---@type string|number
        t.a = 1
        b = t.a
        "#;

        ws.def(code);
        assert_eq!(ws.expr_ty("b"), ws.ty("integer"));
    }

    #[test]
    fn test_assignment_narrow_drops_nil_on_mismatch() {
        let mut ws = VirtualWorkspace::new();

        let code = r#"
        local a ---@type string?
        a = 1
        b = a
        "#;

        ws.def(code);
        assert_eq!(ws.expr_ty("b"), LuaType::IntegerConst(1));
    }

    #[test]
    fn test_doc_member_assignment_falls_back_to_annotation() {
        let mut ws = VirtualWorkspace::new();

        ws.def(
            r#"
            local t = {}
            ---@type string|number
            t.a = true
            b = t.a
        "#,
        );

        let b = ws.expr_ty("b");
        let expected_ty = ws.ty("string|number");
        let expected = ws.humanize_type(expected_ty);
        assert_eq!(ws.humanize_type(b), expected);
    }

    #[test]
    fn test_doc_function_assignment_narrowing() {
        let mut ws = VirtualWorkspace::new();

        let code = r#"
        local i --- @type integer|fun():string
        i = function() end
        _ = i()
        A = i
        "#;

        ws.def(code);

        assert!(ws.has_no_diagnostic(DiagnosticCode::CallNonCallable, code));
        assert!(ws.has_no_diagnostic(DiagnosticCode::NeedCheckNil, code));

        let a = ws.expr_ty("A");
        let a_desc = ws.humanize_type_detailed(a);
        assert_eq!(a_desc, "fun() -> ()");
    }

    #[test]
    fn test_numeric_for_len_expr_narrows_loop_body_value_to_non_nil() {
        let mut ws = VirtualWorkspace::new();

        let code = r#"
        ---@type false|fun(...)[]?
        local calls

        -- `#calls` itself may raise; the body read is what this pins.
        ---@diagnostic disable-next-line: need-check-nil
        for i = 1, #calls do
            calls[i](...)
        end
        "#;

        assert!(ws.has_no_diagnostic(DiagnosticCode::NeedCheckNil, code));
    }

    #[test]
    fn test_issue_224() {
        let mut ws = VirtualWorkspace::new();

        assert!(ws.has_no_diagnostic(
            DiagnosticCode::ReturnTypeMismatch,
            r#"
        --- @class A

        --- @param opts? A
        --- @return A
        function foo(opts)
            opts = opts or {}
            return opts
        end
        "#
        ));
    }

    // Migrated to semantic check/ (new pipeline); condition narrowing (previous elseif condition is false) pending semantic support.
    #[test]
    fn test_elseif() {
        let mut ws = VirtualWorkspace::new();

        assert!(ws.has_no_diagnostic(
            DiagnosticCode::NeedCheckNil,
            r#"
---@class D11
---@field public a string

---@type D11|nil
local a

if not a then
elseif a.a then
    print(a.a)
end

        "#
        ));
    }

    // Migrated to semantic check/ (new pipeline); condition narrowing (previous elseif condition is false) pending semantic support.
    #[test]
    fn test_elseif_chain_keeps_previous_false_conditions() {
        let mut ws = VirtualWorkspace::new_with_init_std_lib();

        assert!(ws.has_no_diagnostic(
            DiagnosticCode::NeedCheckNil,
            r#"
local stat ---@type { size: integer }?
if math.random() > 0.5 then
elseif not stat then
elseif stat.size > 0 then
end
        "#
        ));
    }

    #[test]
    fn test_not_logical_and_return_narrows_rhs_to_truthy() {
        let mut ws = VirtualWorkspace::new();

        assert!(ws.has_no_diagnostic(
            DiagnosticCode::NeedCheckNil,
            r#"
local n ---@type number?
if not (n and n > 0) then
    return
end
n = n + 1
        "#
        ));
    }

    #[test]
    fn test_issue_266() {
        let mut ws = VirtualWorkspace::new();

        assert!(ws.has_no_diagnostic(
            DiagnosticCode::AssignTypeMismatch,
            r#"
        --- @return string
        function baz() end

        local a
        a = baz() -- a has type nil but should be string
        d = a
        "#
        ));

        let d = ws.expr_ty("d");
        let d_desc = ws.humanize_type(d);
        assert_eq!(d_desc, "string");
    }

    #[test]
    fn test_issue_277() {
        let mut ws = VirtualWorkspace::new();

        ws.def(
            r#"
        ---@param t? table
        function myfun3(t)
            if type(t) ~= 'table' then
                return
            end

            a = t
        end
        "#,
        );

        let a = ws.expr_ty("a");
        let a_desc = ws.humanize_type(a);
        assert_eq!(a_desc, "table");
    }

    #[test]
    fn test_docint() {
        let mut ws = VirtualWorkspace::new();

        ws.def(
            r#"
            local stack = 0
            if stack ~= 0 then
                a = stack
            end
        "#,
        );

        let a = ws.expr_ty("a");
        let a_desc = ws.humanize_type(a);
        assert_eq!(a_desc, "integer");
    }

    #[test]
    fn test_issue_921_or_with_empty_table() {
        let mut ws = VirtualWorkspace::new();

        ws.def(
            r#"
            --- @class Opts
            --- @field a? string

            local opts --- @type Opts?

            -- Test expression type: opts or {} should narrow to Opts
            E = opts or {}
            "#,
        );

        let e_ty = ws.expr_ty("E");
        assert_eq!(ws.humanize_type(e_ty), "Opts");
    }

    #[test]
    fn test_issue_921_or_with_table_type() {
        let mut ws = VirtualWorkspace::new();

        ws.def(
            r#"
            local opts --- @type table?

            -- Test with plain table? type
            E = opts or {}
            "#,
        );

        let e_ty = ws.expr_ty("E");
        assert_eq!(ws.humanize_type(e_ty), "table");
    }

    #[test]
    fn test_issue_921_self_assignment_with_table() {
        let mut ws = VirtualWorkspace::new();

        ws.def(
            r#"
            local opts --- @type table?

            opts = opts or {}

            E = opts
            "#,
        );

        let e_ty = ws.expr_ty("E");
        assert_eq!(ws.humanize_type(e_ty), "table");
    }

    #[test]
    fn test_issue_921_self_assignment_with_class_empty_table() {
        let mut ws = VirtualWorkspace::new();

        ws.def(
            r#"
            --- @class Opts
            --- @field a? string

            local opts0 --- @type Opts?
            local opts1 --- @type Opts?

            opts0 = opts0 or {}
            opts1 = opts0 or { a = 'a' }

            E0 = opts0
            E1 = opts1
            "#,
        );

        // After self-assignment opts = opts or {}, opts should be narrowed to Opts
        let e0_ty = ws.expr_ty("E0");
        assert_eq!(ws.humanize_type(e0_ty), "Opts");
        let e1_ty = ws.expr_ty("E1");
        assert_eq!(ws.humanize_type(e1_ty), "Opts");
    }

    #[test]
    fn test_issue_921_and_with_string_nullable() {
        let mut ws = VirtualWorkspace::new();

        ws.def(
            r#"
            --- @class Opts
            --- @field a? string

            local opts --- @type Opts

            -- When opts.a is string?, result should be table|nil
            -- The table {'a'} is inferred as a tuple containing 'a'
            E = opts.a and { 'a' }
            "#,
        );

        let e_ty = ws.expr_ty("E");
        assert_eq!(ws.humanize_type(e_ty), r#"("a")?"#);
    }

    #[test]
    fn test_issue_921_and_with_boolean_nullable_table() {
        let mut ws = VirtualWorkspace::new();

        ws.def(
            r#"
            --- @class Opts
            --- @field b? boolean

            local opts --- @type Opts

            -- When opts.b is boolean?, result should be false|nil|table
            E = opts.b and { 'b' }
            "#,
        );

        let e_ty = ws.expr_ty("E");
        assert_eq!(ws.humanize_type(e_ty), r#"(false|("b"))?"#);
    }

    #[test]
    fn test_issue_921_and_with_boolean_nullable_string() {
        let mut ws = VirtualWorkspace::new();

        ws.def(
            r#"
            local bool --- @type boolean?

            -- When bool is boolean?, result should be false|nil|'a'
            E = bool and 'a'
            "#,
        );

        let e_ty = ws.expr_ty("E");
        assert_eq!(ws.humanize_type(e_ty), r#"(false|"a")?"#);
    }

    #[test]
    fn test_issue_147() {
        let mut ws = VirtualWorkspace::new();

        ws.def(
            r#"
            local d ---@type string?
            if d then
                local d2 = function(...)
                    e = d
                end
            end

        "#,
        );

        let e = ws.expr_ty("e");
        assert_eq!(e, LuaType::String);
    }

    #[test]
    fn test_issue_325() {
        let mut ws = VirtualWorkspace::new();

        ws.def(
            r#"
        while condition do
            local a ---@type string?
            if not a then
                break
            end
            b = a
        end

        "#,
        );

        let b = ws.expr_ty("b");
        assert_eq!(b, LuaType::String);
    }

    #[test]
    fn test_while_loop_post_flow_keeps_incoming_type() {
        let mut ws = VirtualWorkspace::new();

        ws.def(
            r#"
        local condition ---@type boolean
        local value ---@type string?

        while condition do
            value = "loop"
        end

        after_loop = value
        "#,
        );

        assert_eq!(ws.expr_ty("after_loop"), ws.ty("string?"));
    }

    #[test]
    fn test_repeat_loop_post_flow_keeps_body_assignment() {
        let mut ws = VirtualWorkspace::new();

        ws.def(
            r#"
        local condition ---@type boolean
        local value ---@type string?

        repeat
            value = "loop"
        until condition

        after_loop = value
        "#,
        );

        assert_eq!(ws.expr_ty("after_loop"), ws.ty("string"));
    }

    #[test]
    fn test_numeric_for_loop_post_flow_keeps_incoming_type() {
        let mut ws = VirtualWorkspace::new();

        ws.def(
            r#"
        local stop ---@type integer
        local value ---@type string?

        for i = 1, stop do
            value = "loop"
        end

        after_loop = value
        "#,
        );

        assert_eq!(ws.expr_ty("after_loop"), ws.ty("string?"));
    }

    #[test]
    fn test_numeric_for_post_flow_adds_body_assignment_for_print_arg() {
        let mut ws = VirtualWorkspace::new();

        let file_id = ws.def(
            r#"
        ---@class MyClass

        local thing = nil
        for i = 1, 10 do
            thing = {} --[[@as MyClass]]
        end

        print(thing)
        "#,
        );
        let thing_type = last_name_expr_type(&ws, file_id, "thing");
        let thing_type_desc = ws.humanize_type(thing_type);

        assert!(thing_type_desc.contains("MyClass"), "{thing_type_desc}");
    }

    // Fork: upstream pinned `nil` here (the body's write ignored). The body may have run, so
    // the read keeps no exact value: `unknown`, as for a loop-carried read (`widen_if_loop_carried`).
    #[test]
    fn test_dynamic_numeric_for_post_flow_widens_body_assigned_local_for_print_arg() {
        let mut ws = VirtualWorkspace::new();

        let file_id = ws.def(
            r#"
        ---@class MyClass

        local stop ---@type integer
        local thing = nil
        for i = 1, stop do
            thing = {} --[[@as MyClass]]
        end

        print(thing)
        "#,
        );
        let thing_type = last_name_expr_type(&ws, file_id, "thing");

        assert_eq!(ws.humanize_type(thing_type), "unknown");
    }

    #[test]
    fn test_while_true_break_post_flow_adds_body_assignment_for_print_arg() {
        let mut ws = VirtualWorkspace::new();

        let file_id = ws.def(
            r#"
        ---@class MyClass

        local thing = nil
        while true do
            thing = {} --[[@as MyClass]]
            break
        end

        print(thing)
        "#,
        );
        let thing_type = last_name_expr_type(&ws, file_id, "thing");
        let thing_type_desc = ws.humanize_type(thing_type);

        assert!(thing_type_desc.contains("MyClass"), "{thing_type_desc}");
    }

    // Fork: upstream pinned `nil` here (the body's write ignored). The body may have run, so
    // the read keeps no exact value: `unknown`, as for a loop-carried read (`widen_if_loop_carried`).
    #[test]
    fn test_dynamic_while_post_flow_widens_body_assigned_local_for_print_arg() {
        let mut ws = VirtualWorkspace::new();

        let file_id = ws.def(
            r#"
        ---@class MyClass

        local condition ---@type boolean
        local thing = nil
        while condition do
            thing = {} --[[@as MyClass]]
            break
        end

        print(thing)
        "#,
        );
        let thing_type = last_name_expr_type(&ws, file_id, "thing");

        assert_eq!(ws.humanize_type(thing_type), "unknown");
    }

    #[test]
    fn test_while_false_post_flow_ignores_body_assignment_for_print_arg() {
        let mut ws = VirtualWorkspace::new();

        let file_id = ws.def(
            r#"
        ---@class MyClass

        local thing = nil
        while false do
            thing = {} --[[@as MyClass]]
        end

        print(thing)
        "#,
        );
        let thing_type = last_name_expr_type(&ws, file_id, "thing");

        assert_eq!(ws.humanize_type(thing_type), "nil");
    }

    #[test]
    #[timeout(5000)]
    fn test_unreachable_continue_loop_after_return_does_not_cycle() {
        let mut ws = VirtualWorkspace::new();
        let mut emmyrc = ws.get_emmyrc();
        emmyrc.runtime.version = EmmyrcLuaVersion::LuaJIT2;
        ws.update_emmyrc(emmyrc);

        ws.def(
            r#"
        local side_effect = 0
        return boolean

        local continue_counter = 0
        for i = 1, 5 do
            if i % 2 == 0 then
                continue
            end
            continue_counter = continue_counter + 1
        end
        "#,
        );
    }

    #[test]
    fn test_for_in_loop_post_flow_keeps_incoming_type_after_break() {
        let mut ws = VirtualWorkspace::new_with_init_std_lib();

        ws.def(
            r#"
        local value ---@type string?

        for _, _value in ipairs({ "loop" }) do
            value = "loop"
            break
        end

        after_loop = value
        "#,
        );

        assert_eq!(ws.expr_ty("after_loop"), ws.ty("string?"));
    }

    #[test]
    fn test_nested_while_loop_post_flow_keeps_incoming_type() {
        let mut ws = VirtualWorkspace::new();

        ws.def(
            r#"
        local outer_condition ---@type boolean
        local inner_condition ---@type boolean
        local value ---@type string?

        while outer_condition do
            while inner_condition do
                value = "loop"
                break
            end

            break
        end

        after_loop = value
        "#,
        );

        assert_eq!(ws.expr_ty("after_loop"), ws.ty("string?"));
    }

    #[test]
    fn test_issue_347() {
        let mut ws = VirtualWorkspace::new();

        assert!(ws.has_no_diagnostic(
            DiagnosticCode::ReturnTypeMismatch,
            r#"
        --- @param x 'a'|'b'
        --- @return 'a'|'b'
        function foo(x)
        if x ~= 'a' and x ~= 'b' then
            error('invalid behavior')
        end

        return x
        end
        "#,
        ));
    }

    #[test]
    fn test_issue_339() {
        let mut ws = VirtualWorkspace::new();

        ws.def(
            r#"
        --- @class A

        local a --- @type A|string

        if type(a) == 'table' then
            b = a -- a should be A
        else
            c = a -- a should be string
        end
        "#,
        );

        let b = ws.expr_ty("b");
        let b_expected = ws.ty("A");
        assert_eq!(b, b_expected);

        let c = ws.expr_ty("c");
        let c_expected = ws.ty("string");
        assert_eq!(c, c_expected);
    }

    #[test]
    fn test_narrow_after_error_branches() {
        let mut ws = VirtualWorkspace::new();

        ws.def(
            r#"
        local r --- @type string?
        local a --- @type boolean
        if not r then
            if a then
                error()
            else
                error()
            end
        end

        b = r -- should be string
        "#,
        );

        let b = ws.expr_ty("b");
        assert_eq!(b, LuaType::String);
    }

    #[test]
    fn test_issue_877_never_return_call_narrows_after_guard() {
        let mut ws = VirtualWorkspace::new();

        let source = r#"
        ---@param _num integer
        local function accept_num(_num)
        end

        ---@return never
        local function panic()
            error("panic!")
        end

        ---@type integer?
        local num
        if num == nil then
            panic()
        end

        accept_num(num)
        after_guard = num
        "#;

        assert!(ws.has_no_diagnostic(DiagnosticCode::ParamTypeMismatch, source));
        assert_eq!(ws.expr_ty("after_guard"), LuaType::Integer);
    }

    #[test]
    fn test_never_return_call_after_branch_statement_narrows_after_guard() {
        let mut ws = VirtualWorkspace::new();

        ws.def(
            r#"
        ---@return never
        local function panic()
            error("panic!")
        end

        ---@type integer?
        local num
        if num == nil then
            local reason = "bad"
            panic()
        end

        after_guard = num
        "#,
        );

        assert_eq!(ws.expr_ty("after_guard"), LuaType::Integer);
    }

    #[test]
    fn test_unknown_type() {
        let mut ws = VirtualWorkspace::new();

        ws.def(
            r#"
        local a
        b = a
        "#,
        );

        let b = ws.expr_ty("b");
        let b_expected = ws.ty("nil");
        assert_eq!(b, b_expected);
    }

    #[test]
    fn test_issue_367() {
        let mut ws = VirtualWorkspace::new();

        ws.def(
            r#"
        local files
        local function init()
            if files then
                return
            end
            files = {}
            a = files -- a 与 files 现在均为 nil
        end
        "#,
        );

        let a = ws.expr_ty("a");
        assert!(a != LuaType::Nil);

        ws.def(
            r#"
            ---@alias D10.data
            ---| number
            ---| string
            ---| boolean
            ---| table
            ---| nil

            ---@param data D10.data
            local function init(data)
                ---@cast data table

                b = data -- data 现在仍为 `10.data` 而不是 `table`
            end
            "#,
        );

        let b = ws.expr_ty("b");
        let b_desc = ws.humanize_type(b);
        assert_eq!(b_desc, "table");
    }

    #[test]
    fn test_issue_1045() {
        let mut ws = VirtualWorkspace::new();
        ws.def(
            r#"
            local f = {
                [8] = function(aaa)
                    ---@cast aaa number
                    b = aaa
                end
            }
            "#,
        );

        let b = ws.expr_ty("b");
        let b_desc = ws.humanize_type(b);
        assert_eq!(b_desc, "number");
    }

    #[test]
    fn test_issue_364() {
        let mut ws = VirtualWorkspace::new();

        assert!(ws.has_no_diagnostic(
            DiagnosticCode::NeedCheckNil,
            r#"
            ---@param k integer
            ---@param t table<integer,integer>
            function foo(k, t)
                if t and t[k] then
                    return t[k]
                end

                if t then
                    -- t is nil -- incorrect
                    t[k] = 1 -- t may be nil -- incorrect
                end
            end
            "#,
        ));
    }

    #[test]
    fn test_issue_382() {
        let mut ws = VirtualWorkspace::new();
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::NeedCheckNil,
            r#"
            ---@class Trigger

            ---@class Event
            ---@field private wait_pushing? Trigger[]
            local M


            ---@param trigger Trigger
            function M:add_trigger(trigger)
                if not self.wait_pushing then
                    self.wait_pushing = {}
                end
                self.wait_pushing[1] = trigger
            end

            ---@private
            function M:check_waiting()
                if self.wait_pushing then
                end
            end
            "#,
        ));
    }

    #[test]
    fn test_issue_369() {
        let mut ws = VirtualWorkspace::new();

        ws.def(
            r#"
            --- @enum myenum
            local myenum = { A = 1 }

            --- @param x myenum|{}
            function foo(x)
                if type(x) ~= 'table' then
                    a = x
                else
                    b = x
                end
            end
        "#,
        );

        let a = ws.expr_ty("a");
        let a_expected = ws.ty("myenum");
        assert_eq!(a, a_expected);

        let b = ws.expr_ty("b");
        let b_expected = ws.ty("{}");
        assert_eq!(b, b_expected);
    }

    #[test]
    fn test_issue_373() {
        let mut ws = VirtualWorkspace::new();

        ws.def(
            r#"
            --- @alias myalias string|string[]

            --- @param x myalias
            function foo(x)
                if type(x) == 'string' then
                    a = x
                elseif type(x) == 'table' then
                    b = x
                end
            end
        "#,
        );

        let a = ws.expr_ty("a");
        let a_expected = ws.ty("string");
        assert_eq!(a, a_expected);

        let b = ws.expr_ty("b");
        let b_expected = ws.ty("string[]");
        assert_eq!(b, b_expected);
    }

    #[test]
    fn test_call_cast() {
        let mut ws = VirtualWorkspace::new();

        ws.def(
            r#"

            ---@return boolean
            ---@return_cast n integer
            local function isInteger(n)
                return true
            end

            local a ---@type integer | string

            if isInteger(a) then
                d = a
            else
                e = a
            end

        "#,
        );

        let d = ws.expr_ty("d");
        let d_expected = ws.ty("integer");
        assert_eq!(d, d_expected);

        let e = ws.expr_ty("e");
        let e_expected = ws.ty("string");
        assert_eq!(e, e_expected);
    }

    #[test]
    fn test_call_cast2() {
        let mut ws = VirtualWorkspace::new();

        ws.def(
            r#"

        ---@class My2

        ---@class My1

        ---@class My3:My2,My1
        local m = {}


        ---@return boolean
        ---@return_cast self My1
        function m:isMy1()
        end

        ---@return boolean
        ---@return_cast self My2
        function m:isMy2()
        end

        if m:isMy1() then
            a = m
        elseif m:isMy2() then
            b = m
        end
        "#,
        );

        let a = ws.expr_ty("a");
        let a_expected = ws.ty("My1");
        assert_eq!(a, a_expected);

        let b = ws.expr_ty("b");
        let b_expected = ws.ty("My2");
        assert_eq!(b, b_expected);
    }

    #[test]
    fn test_issue_423() {
        let mut ws = VirtualWorkspace::new();

        assert!(ws.has_no_diagnostic(
            DiagnosticCode::AssignTypeMismatch,
            r#"
        --- @return string?
        local function bar() end

        --- @param a? string
        function foo(a)
        if not a then
            a = bar()
            assert(a)
        end

        --- @type string
        local _ = a -- incorrect error
        end
        "#,
        ));
    }

    #[test]
    fn test_issue_472() {
        let mut ws = VirtualWorkspace::new();

        assert!(ws.has_no_diagnostic(
            DiagnosticCode::UnnecessaryIf,
            r#"
            worldLightLevel = 0
            worldLightColor = 0
            Gmae = {}
            ---@param color integer
            ---@param level integer
            function Game.setWorldLight(color, level)
                local previousColor = worldLightColor
                local previousLevel = worldLightLevel

                worldLightColor = color
                worldLightLevel = level

                if worldLightColor ~= previousColor or worldLightLevel ~= previousLevel then
                    -- Do something...
                end
            end
            "#
        ))
    }

    #[test]
    fn test_issue_478() {
        let mut ws = VirtualWorkspace::new();

        assert!(ws.has_no_diagnostic(
            DiagnosticCode::ReturnTypeMismatch,
            r#"
            --- @param line string
            --- @param b boolean
            --- @return string
            function foo(line, b)
                return b and line or line
            end
            "#
        ));
    }

    #[test]
    fn test_issue_491() {
        let mut ws = VirtualWorkspace::new();

        assert!(ws.has_no_diagnostic(
            DiagnosticCode::ReturnTypeMismatch,
            r#"
            ---@param srow integer?
            function foo(srow)
                srow = srow or 0

                return function()
                    ---@return integer
                    return function()
                        return srow
                    end
                end
            end
            "#
        ));
    }

    #[test]
    fn test_issue_288() {
        let mut ws = VirtualWorkspace::new_with_init_std_lib();

        ws.def(
            r#"
                --- @alias MyFun fun(): string[]
                local f --- @type MyFun

                if type(f) == 'function' then
                     _, res = pcall(f)
                end
            "#,
        );

        let res = ws.expr_ty("res");
        let expected_ty = ws.ty("string|string[]");
        assert_eq!(res, expected_ty);
    }

    #[test]
    fn test_issue_480() {
        let mut ws = VirtualWorkspace::new_with_init_std_lib();

        ws.has_no_diagnostic(
            DiagnosticCode::UnnecessaryAssert,
            r#"
            --- @param a integer?
            --- @param c boolean
            function foo(a, c)
                if c then
                    a = 1
                end

                assert(a)
            end
            "#,
        );
    }

    #[test]
    fn test_issue_526() {
        let mut ws = VirtualWorkspace::new();

        ws.def(
            r#"
            --- @alias A { kind: 'A'}
            --- @alias B { kind: 'B'}

            local x --- @type A|B

            if x.kind == 'A' then
                a = x
                return
            end

            b = x
            "#,
        );

        let a = ws.expr_ty("a");
        let a_expected = ws.ty("A");
        assert_eq!(a, a_expected);
        let b = ws.expr_ty("b");
        let b_expected = ws.ty("B");
        assert_eq!(b, b_expected);
    }

    #[test]
    fn test_issue_583() {
        let mut ws = VirtualWorkspace::new_with_init_std_lib();

        ws.has_no_diagnostic(
            DiagnosticCode::AssignTypeMismatch,
            r#"
            --- @param sha string
            local function get_hash_color(sha)
            local r, g, b = sha:match('(%x)%x(%x)%x(%x)')
            assert(r and g and b, 'Invalid hash color')
            local _ = r --- @type string
            local _ = g --- @type string
            local _ = b --- @type string
            end
            "#,
        );
    }

    #[test]
    fn test_issue_584() {
        let mut ws = VirtualWorkspace::new_with_init_std_lib();

        ws.has_no_diagnostic(
            DiagnosticCode::AssignTypeMismatch,
            r#"
            local function foo()
                for _ in ipairs({}) do
                    break
                end

                local a
                if a == nil then
                    a = 1
                    local _ = a --- @type integer
                end
            end
            "#,
        );
    }

    #[test]
    fn test_feature_inherit_flow_from_const_local() {
        let mut ws = VirtualWorkspace::new_with_init_std_lib();

        ws.def(
            r#"
            local ret --- @type string | nil

            local h = type(ret) == "string"
            if h then
                a = ret
            end

            local e = type(ret)
            if e == "string" then
                b = ret
            end
            "#,
        );

        let a = ws.expr_ty("a");
        let a_expected = ws.ty("string");
        assert_eq!(a, a_expected);
        let b = ws.expr_ty("b");
        let b_expected = ws.ty("string");
        assert_eq!(b, b_expected);
    }

    #[test]
    fn test_feature_initializer_alias_keeps_flow_type() {
        let mut ws = VirtualWorkspace::new_with_init_std_lib();

        ws.def(
            r#"
            local x --- @type string | integer

            if type(x) ~= "string" then
                return
            end

            local y = x
            after = y
            "#,
        );

        let after = ws.expr_ty("after");
        let after_expected = ws.ty("string");
        assert_eq!(after, after_expected);
    }

    #[test]
    fn test_feature_const_local_alias_chain_does_not_inherit_flow() {
        let mut ws = VirtualWorkspace::new_with_init_std_lib();

        ws.def(
            r#"
            local ret --- @type string | nil

            local is_string = type(ret) == "string"
            local ok = is_string
            if ok then
                a = ret
            end
            "#,
        );

        let a = ws.expr_ty("a");
        let a_expected = ws.ty("string?");
        assert_eq!(a, a_expected);
    }

    #[test]
    fn test_feature_generic_type_guard() {
        let mut ws = VirtualWorkspace::new();

        ws.def(
            r#"
            ---@generic T
            ---@param type `T`
            ---@return TypeGuard<T>
            local function instanceOf(inst, type)
                return true
            end

            local ret --- @type string | nil

            if instanceOf(ret, "string") then
                a = ret
            end
            "#,
        );

        let a = ws.expr_ty("a");
        let a_expected = ws.ty("string");
        assert_eq!(a, a_expected);
    }

    #[test]
    fn test_feature_type_guard_narrows_parent_to_child() {
        let mut ws = VirtualWorkspace::new();

        ws.def(
            r#"
            ---@alias TypeGuard<T> boolean

            ---@class Parent
            ---@class Child : Parent
            ---@field test fun(): void

            ---@param instance Parent
            ---@return TypeGuard<Child>
            local function instance_of_child(instance)
                return true
            end

            local value ---@type Parent

            if instance_of_child(value) then
                narrowed = value
            end
            "#,
        );

        assert_eq!(ws.expr_ty("narrowed"), ws.ty("Child"));
    }

    #[test]
    fn test_issue_598() {
        let mut ws = VirtualWorkspace::new_with_init_std_lib();
        ws.def(
            r#"
            ---@class A<T>
            A = {}
            ---@class IDisposable
            ---@class B<T>: IDisposable

            ---@class AnonymousObserver<T>: IDisposable

            ---@generic T
            ---@return AnonymousObserver<T>
            function createAnonymousObserver()
            end
            "#,
        );
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::ReturnTypeMismatch,
            r#"
                ---@param observer fun(value: T) | B<T>
                ---@return IDisposable
                function A:subscribe(observer)
                    local typ = type(observer)
                    if typ == 'function' then
                        ---@cast observer fun(value: T)
                        observer = createAnonymousObserver()
                    elseif typ == 'table' then
                        ---@cast observer -function
                        observer = createAnonymousObserver()
                    end

                    return observer
                end
            "#,
        ));

        assert!(!ws.has_no_diagnostic(
            DiagnosticCode::ReturnTypeMismatch,
            r#"
                ---@param observer fun(value: T) | B<T>
                ---@return IDisposable
                function A:test2(observer)
                    local typ = type(observer)
                    if typ == 'table' then
                        ---@cast observer -function
                        observer = createAnonymousObserver()
                    end

                    return observer
                end
            "#,
        ));
    }

    #[test]
    fn test_assignment_in_all_type_alias_branches_drops_original_union() {
        let mut ws = VirtualWorkspace::new_with_init_std_lib();
        ws.def(
            r#"
            ---@class FlowAliasA
            local A

            ---@class FlowAliasDisposable

            ---@class FlowAliasAnonymousObserver: FlowAliasDisposable

            ---@return FlowAliasAnonymousObserver
            local function createAnonymousObserver()
            end

            ---@param observer fun() | string
            function A:subscribe(observer)
                local typ = type(observer)
                if typ == 'function' then
                    observer = createAnonymousObserver()
                elseif typ == 'string' then
                    observer = createAnonymousObserver()
                else
                    after_else_observer = observer
                end

                after_observer = observer
            end
            "#,
        );
        let after_else_observer = ws.expr_ty("after_else_observer");
        assert_eq!(ws.humanize_type(after_else_observer), "never");
        let after_observer = ws.expr_ty("after_observer");
        assert_eq!(
            ws.humanize_type(after_observer),
            "FlowAliasAnonymousObserver"
        );

        assert!(ws.has_no_diagnostic(
            DiagnosticCode::ReturnTypeMismatch,
            r#"
            ---@class A
            local A

            ---@class IDisposable

            ---@class AnonymousObserver: IDisposable

            ---@return AnonymousObserver
            local function createAnonymousObserver()
            end

            ---@param observer fun() | string
            ---@return IDisposable
            function A:subscribe(observer)
                local typ = type(observer)
                if typ == 'function' then
                    ---@diagnostic disable-next-line: assign-type-mismatch
                    observer = createAnonymousObserver()
                elseif typ == 'string' then
                    ---@diagnostic disable-next-line: assign-type-mismatch
                    observer = createAnonymousObserver()
                end

                return observer
            end
            "#,
        ));
    }

    #[test]
    fn test_issue_524() {
        let mut ws = VirtualWorkspace::new();
        ws.def(
            r#"
            ---@type string[]
            local d = {}

            if #d == 2 then
                a = d[1]
                b = d[2]
                c = d[3]
            end

            for i = 1, #d do
                e = d[i]
            end
            "#,
        );

        let a = ws.expr_ty("a");
        let a_expected = ws.ty("string");
        assert_eq!(a, a_expected);
        let b = ws.expr_ty("b");
        let b_expected = ws.ty("string");
        assert_eq!(b, b_expected);
        let c = ws.expr_ty("c");
        let c_expected = ws.ty("string?");
        assert_eq!(c, c_expected);
        let e = ws.expr_ty("e");
        let e_expected = ws.ty("string");
        assert_eq!(e, e_expected);
    }

    #[test]
    fn test_issue_600() {
        let mut ws = VirtualWorkspace::new();
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::NeedCheckNil,
            r#"
            ---@class Test2
            ---@field test string[]
            ---@field test2? string
            local a = {}
            if a.test[1] and a.test[1].char(123) then

            end
            "#,
        ));
    }

    #[test]
    fn test_issue_585() {
        let mut ws = VirtualWorkspace::new_with_init_std_lib();
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::AssignTypeMismatch,
            r#"
            local a --- @type type?

            if type(a) == 'string' then
                local _ = a --- @type type
            end
            "#,
        ));
    }

    #[test]
    fn test_issue_627() {
        let mut ws = VirtualWorkspace::new();
        ws.def(
            r#"
            ---@class A
            ---@field type "point"
            ---@field handle number

            ---@class B
            ---@field type "unit"
            ---@field handle string

            ---@param a number
            function testA(a)
            end
            ---@param a string
            function testB(a)
            end
            "#,
        );
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::ParamTypeMismatch,
            r#"
                ---@param target A | B
                function test(target)
                    if target.type == 'point' then
                        testA(target.handle)
                    end
                    if target.type == 'unit' then
                        testB(target.handle)
                    end
                end
            "#,
        ));
    }

    #[test]
    fn test_issue_622() {
        let mut ws = VirtualWorkspace::new();
        ws.def(
            r#"
            ---@class Test.A
            ---@field base number
            ---@field add number
            T = {}

            ---@enum Test.op
            Op = {
                base = "base",
                add = "add",
            };
            "#,
        );
        ws.def(
            r#"
            ---@param op Test.op
            ---@param value number
            ---@return boolean
            function T:SetValue(op, value)
                local oldValue = self[op]
                if oldValue == value then
                    return false
                end
                A = oldValue
                return true
            end
            "#,
        );
        let a = ws.expr_ty("A");
        assert_eq!(ws.humanize_type(a), "number");
    }

    #[test]
    fn test_nil_1() {
        let mut ws = VirtualWorkspace::new();
        ws.def(
            r#"
            ---@type number?
            local angle

            if angle ~= nil and angle >= 0 then
                A = angle
            end

            "#,
        );
        let a = ws.expr_ty("A");
        assert_eq!(ws.humanize_type(a), "number");
    }

    #[test]
    fn test_type_narrow() {
        let mut ws = VirtualWorkspace::new();
        let file_id = ws.def(
            r#"
            ---@generic T: table
            ---@param obj T | function
            ---@return T?
            function bindGC(obj)
                if type(obj) == 'table' then
                    A = obj
                end
            end
            "#,
        );

        // The declaration type must be asserted in its own file: reading the global from a
        // consumer file intentionally degrades a generic parameter to `unknown`
        // (`sanitize_global_generic_decl`, pinned by
        // `generic_test::test_local_generics_in_global_scope`), so `ws.expr_ty("A")`
        // cannot observe the narrowed `T`.
        let model = ws.analysis.semantic_model(file_id);
        let decl = model.global_decl("A").expect("global A must be declared");
        let typ = model.type_of_decl(&decl).expect("A must have a type");
        assert_eq!(ws.humanize_type(typ), "T");
    }

    #[test]
    fn test_issue_630() {
        let mut ws = VirtualWorkspace::new_with_init_std_lib();
        ws.def(
            r#"
            ---@class A
            ---@field Abc string?
            A = {}
            "#,
        );
        ws.def(
            r#"
            function A:test()
                if not rawget(self, 'Abc') then
                    self.Abc = "a"
                end

                B = self.Abc
                C = self
            end
            "#,
        );
        let a = ws.expr_ty("B");
        assert_eq!(ws.humanize_type(a), "string");
        let c = ws.expr_ty("C");
        assert_eq!(ws.humanize_type(c), "A");
    }

    #[test]
    fn test_error_function() {
        let mut ws = VirtualWorkspace::new_with_init_std_lib();
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::NeedCheckNil,
            r#"
                ---@class Result
                ---@field value string?
                Result = {}

                function getValue()
                    ---@type Result?
                    local result

                    if result then
                        error(result.value)
                    end
                end
            "#,
        ));
    }

    #[test]
    fn test_array_flow() {
        let mut ws = VirtualWorkspace::new_with_init_std_lib();
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::NeedCheckNil,
            r#"
            for i = 1, #_G.arg do
                print(_G.arg[i].char())
            end
            "#,
        ));
    }

    #[test]
    fn test_issue_641() {
        let mut ws = VirtualWorkspace::new_with_init_std_lib();
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::AssignTypeMismatch,
            r#"
            local b --- @type boolean
            local tar = b and 'a' or 'b'

            if tar == 'a' then
            end

            --- @type 'a'|'b'
            local _ = tar
            "#,
        ));
    }

    #[test]
    fn test_self_1() {
        let mut ws = VirtualWorkspace::new();
        ws.def(
            r#"
            ---@class Node
            ---@field parent? Node

            ---@class Subject<T>: Node
            ---@field package root? Node
            Subject = {}
            "#,
        );
        ws.def(
            r#"
            function Subject:add()
                if self == self.parent then
                    A = self
                end
            end
            "#,
        );
        let a = ws.expr_ty("A");
        assert_eq!(ws.humanize_type(a), "Node");
    }

    #[test]
    fn test_return_cast_multi_file() {
        let mut ws = VirtualWorkspace::new();
        ws.def_file(
            "test.lua",
            r#"
            local M = {}

            --- @return boolean
            --- @return_cast _obj function
            function M.is_callable(_obj) end

            return M
            "#,
        );
        ws.def(
            r#"
            local test = require("test")

            local obj

            if test.is_callable(obj) then
                o = obj
            end
            "#,
        );
        let a = ws.expr_ty("o");
        let expected = LuaType::Function;
        assert_eq!(a, expected);
    }

    #[test]
    fn test_return_cast_local_alias() {
        let mut ws = VirtualWorkspace::new();
        ws.def_file(
            "test.lua",
            r#"
            local M = {}

            --- @return boolean
            --- @return_cast _obj function
            function M.is_callable(_obj) end

            return M
            "#,
        );
        ws.def(
            r#"
            local test = require("test")
            local is_callable = test.is_callable

            local obj

            if is_callable(obj) then
                o = obj
            end
            "#,
        );
        let a = ws.expr_ty("o");
        let expected = LuaType::Function;
        assert_eq!(a, expected);
    }

    #[test]
    fn test_issue_734() {
        let mut ws = VirtualWorkspace::new();
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::AssignTypeMismatch,
            r#"
local a --- @type string[]

assert(#a >= 1)

--- @type string
_ = a[1]

assert(#a == 1)

--- @type string
_ = a[1]

--- @type string
_2 = a[1]
            "#
        ));
    }

    #[test]
    fn test_issue_1207_lesser_array_length_guards() {
        let mut ws = VirtualWorkspace::new();
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::AssignTypeMismatch,
            r#"
local a --- @type string[]
if #a <= 1 then error() end

--- @type string
_ = a[2]

local b --- @type string[]
if #b < 2 then error() end

--- @type string
_ = b[2]
            "#
        ));
    }

    #[test]
    fn test_issue_1207_array_length_bound_does_not_overflow() {
        let mut ws = VirtualWorkspace::new();
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::AssignTypeMismatch,
            r#"
local a --- @type string[]
if #a <= 9223372036854775807 then error() end

--- @type string
_ = a[1]
            "#
        ));
    }

    #[test]
    fn test_issue_1207_empty_else_preserves_array_length_guard() {
        let mut ws = VirtualWorkspace::new();
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::AssignTypeMismatch,
            r#"
local a --- @type string[]
if not (#a > 1) then error() else end

--- @type string
_ = a[2]
            "#
        ));
    }

    #[test]
    fn test_return_cast_with_fallback() {
        let mut ws = VirtualWorkspace::new();

        ws.def(
            r#"
            ---@class Creature

            ---@class Player: Creature

            ---@class Monster: Creature

            ---@return boolean
            ---@return_cast creature Player else Monster
            local function isPlayer(creature)
                return true
            end

            local creature ---@type Creature

            if isPlayer(creature) then
                a = creature
            else
                b = creature
            end
            "#,
        );

        let a = ws.expr_ty("a");
        let a_expected = ws.ty("Player");
        assert_eq!(a, a_expected);

        let b = ws.expr_ty("b");
        let b_expected = ws.ty("Monster");
        assert_eq!(b, b_expected);
    }

    #[test]
    fn test_return_cast_with_fallback_self() {
        let mut ws = VirtualWorkspace::new();

        ws.def(
            r#"
            ---@class Creature

            ---@class Player: Creature

            ---@class Monster: Creature
            local m = {}

            ---@return boolean
            ---@return_cast self Player else Monster
            function m:isPlayer()
            end

            if m:isPlayer() then
                a = m
            else
                b = m
            end
            "#,
        );

        let a = ws.expr_ty("a");
        let a_expected = ws.ty("Player");
        assert_eq!(a, a_expected);

        let b = ws.expr_ty("b");
        let b_expected = ws.ty("Monster");
        assert_eq!(b, b_expected);
    }

    #[test]
    fn test_return_cast_backward_compatibility() {
        let mut ws = VirtualWorkspace::new();

        ws.def(
            r#"
            ---@return boolean
            ---@return_cast n integer
            local function isInteger(n)
                return true
            end

            local a ---@type integer | string

            if isInteger(a) then
                d = a
            else
                e = a
            end
            "#,
        );

        let d = ws.expr_ty("d");
        let d_expected = ws.ty("integer");
        assert_eq!(d, d_expected);

        // Should still use the original behavior (remove integer from union)
        let e = ws.expr_ty("e");
        let e_expected = ws.ty("string");
        assert_eq!(e, e_expected);
    }

    #[test]
    fn test_issue_868() {
        let mut ws = VirtualWorkspace::new();

        ws.has_no_diagnostic(
            DiagnosticCode::AssignTypeMismatch,
            r#"
            local a --- @type string|{foo:boolean, bar:string}

            if a.foo then
                --- @type string
                local _ = a.bar
            end
            "#,
        );
    }

    #[test]
    fn test_or_empty_table_non_table_compatible() {
        let mut ws = VirtualWorkspace::new();

        ws.def(
            r#"
            local a --- @type string?

            -- When left type is NOT table-compatible, should not narrow
            E = a or {}
            "#,
        );

        let e_ty = ws.expr_ty("E");
        // string? or {} results in string|table (empty table becomes table)
        assert_eq!(ws.humanize_type(e_ty), "(string|table)");
    }

    #[test]
    fn test_or_empty_table_with_nonempty_class() {
        let mut ws = VirtualWorkspace::new();

        ws.def(
            r#"
            --- @class MyClass
            --- @field x number

            local obj --- @type MyClass?

            E = obj or {}
            "#,
        );

        let e_ty = ws.expr_ty("E");
        assert_eq!(ws.humanize_type(e_ty), "(MyClass|table)");
    }

    #[test]
    fn test_or_table_literal_with_required_fields_narrows_to_class() {
        let mut ws = VirtualWorkspace::new();

        ws.def(
            r#"
            --- @class Foo
            --- @field [integer] string
            --- @field other number

            local foo --- @type Foo?

            E = foo or { other = 5 }
            "#,
        );

        let e_ty = ws.expr_ty("E");
        assert_eq!(ws.humanize_type(e_ty), "Foo");
    }

    #[test]
    fn test_or_empty_table_union_of_tables() {
        let mut ws = VirtualWorkspace::new();

        ws.def(
            r#"
            --- @class A
            --- @field a number

            --- @class B
            --- @field b string

            local obj --- @type (A|B)?

            -- Union of class types is table-compatible
            E = obj or {}
            "#,
        );

        let e_ty = ws.expr_ty("E");
        let type_str = ws.humanize_type_detailed(e_ty);
        assert_eq!(type_str, "(A|B|table)");
    }

    #[test]
    fn test_assignment_from_wider_single_return_call_drops_branch_narrowing() {
        let mut ws = VirtualWorkspace::new();

        ws.def(
            r#"
            ---@class Foo
            ---@field kind "foo"
            ---@field a integer

            ---@class Bar
            ---@field kind "bar"
            ---@field b integer

            ---@param ok boolean
            ---@return Foo|Bar
            local function pick(ok)
                if ok then
                    return { kind = "foo", a = 1 }
                end

                return { kind = "bar", b = 2 }
            end

            local ok ---@type boolean
            local x ---@type Foo|Bar

            if x.kind == "foo" then
                x = pick(ok)
                after_assign = x
            end
            "#,
        );

        assert_eq!(ws.expr_ty("after_assign"), ws.ty("Foo|Bar"));
    }

    #[test]
    fn test_assignment_from_call_index_rhs_keeps_precise_rhs_type() {
        let mut ws = VirtualWorkspace::new();

        ws.def(
            r#"
            ---@class Foo
            ---@field kind "foo"

            ---@class Bar
            ---@field kind "bar"

            ---@class Baz
            ---@field kind "baz"

            ---@class Box
            ---@field value Bar

            ---@return Box
            local function get_box()
            end

            local x ---@type Foo|Bar|Baz

            if x.kind == "foo" then
                x = get_box().value
                after_assign = x
            end
            "#,
        );

        assert_eq!(ws.expr_ty("after_assign"), ws.ty("Bar"));
    }

    #[test]
    fn test_assignment_table_rhs_keeps_multiple_narrowed_field_values() {
        let mut ws = VirtualWorkspace::new();

        ws.def(
            r#"
            ---@class LeftFoo
            ---@field kind "foo"

            ---@class LeftBar
            ---@field kind "bar"

            ---@class RightBaz
            ---@field kind "baz"

            ---@class RightQux
            ---@field kind "qux"

            local left ---@type LeftFoo|LeftBar
            local right ---@type RightBaz|RightQux

            if left.kind == "foo" and right.kind == "baz" then
                local pair = { left = left, right = right }
                after_left = pair.left
                after_right = pair.right
            end
            "#,
        );

        assert_eq!(ws.expr_ty("after_left"), ws.ty("LeftFoo"));
        assert_eq!(ws.expr_ty("after_right"), ws.ty("RightBaz"));
    }

    #[test]
    fn test_assignment_and_rhs_keeps_narrowed_index_on_second_operand() {
        let mut ws = VirtualWorkspace::new();

        ws.def(
            r#"
            ---@class Left

            ---@class RightFoo
            ---@field kind "foo"
            ---@field value string

            ---@class RightBar
            ---@field kind "bar"
            ---@field value integer

            local left ---@type Left?
            local right ---@type RightFoo|RightBar

            if left and right.kind == "foo" then
                local result = left and right.value
                after_assign = result
            end
            "#,
        );

        assert_eq!(ws.expr_ty("after_assign"), ws.ty("string"));
    }

    #[test]
    fn test_assignment_rhs_keeps_multiple_flow_dependencies() {
        let mut ws = VirtualWorkspace::new();
        let left_guards = "if not left then return end\n".repeat(STACKED_TYPE_GUARDS);
        let right_guards = "if not right then return end\n".repeat(STACKED_TYPE_GUARDS);

        let block = format!(
            r#"
        ---@class Pattern
        ---@operator mul(Pattern): Pattern

        ---@class PatternFactory
        ---@field new fun(value: string): Pattern

        local factory ---@type PatternFactory
        local left ---@type Pattern?
        local right ---@type Pattern?

        {left_guards}
        {right_guards}
        left = left * factory.new("x") * right
        after_assign = left
        "#,
        );

        ws.def(&block);
        let after_assign = ws.expr_ty("after_assign");
        assert_eq!(ws.humanize_type(after_assign), "Pattern");
    }

    #[test]
    fn test_assignment_binary_rhs_replays_non_self_dependency() {
        let mut ws = VirtualWorkspace::new();
        ws.def(
            r#"
        ---@class FooValue
        ---@field kind "foo"
        ---@field value integer

        ---@class BarValue
        ---@field kind "bar"
        ---@field value string

        local right ---@type FooValue|BarValue

        if right.kind == "foo" then
            local value
            value = right.value + 1
            after_assign = value
        end
        "#,
        );

        let after_assign = ws.expr_ty("after_assign");
        assert_eq!(ws.humanize_type(after_assign), "integer");
    }

    #[test]
    fn test_assignment_rhs_keeps_flow_dependent_concat_operator() {
        let mut ws = VirtualWorkspace::new();
        ws.def(
            r#"
        ---@class Rope
        ---@operator concat(Rope): Rope

        local left ---@type Rope?
        local right ---@type Rope?

        if not left then return end
        if not right then return end
        left = left .. right
        after_assign = left
        "#,
        );

        let after_assign = ws.expr_ty("after_assign");
        assert_eq!(ws.humanize_type(after_assign), "Rope");
    }

    #[test]
    fn test_assignment_rhs_keeps_flow_dependent_add_operator() {
        let mut ws = VirtualWorkspace::new();
        ws.def(
            r#"
        ---@class Counter
        ---@operator add(Counter): Counter

        local left ---@type Counter?
        local right ---@type Counter?

        if not left then return end
        if not right then return end
        left = left + right
        after_assign = left
        "#,
        );

        let after_assign = ws.expr_ty("after_assign");
        assert_eq!(ws.humanize_type(after_assign), "Counter");
    }

    #[test]
    fn test_issue_1180_self_assignment_replays_antecedent_type() {
        let mut ws = VirtualWorkspace::new();
        ws.def(
            r#"
        local index = 1
        index = index - 1
        after_assign = index
        "#,
        );

        assert_eq!(ws.expr_ty("after_assign"), ws.ty("integer"));
    }

    #[test]
    fn test_issue_1180_while_loop_preserves_integer_self_assignments() {
        let mut ws = VirtualWorkspace::new_with_init_std_lib();
        let file_id = ws.def(
            r#"
        function test()
            local arr = {1, 2, 3, 4, "hello", 6, false, 7}
            local index = 1

            while index <= #arr do
                local v = arr[index]

                if type(v) == "boolean" then
                    table.remove(arr, index)
                    index = index - 1
                    print(index)
                end

                index = index + 1
            end
        end
        "#,
        );
        let index_type = last_name_expr_type(&ws, file_id, "index");

        assert_eq!(ws.humanize_type(index_type), "integer");
    }

    #[test]
    #[timeout(5000)]
    fn test_issue_1114_repeated_self_dependent_assignments_build_semantic_model() {
        let cases = [
            (
                "concat",
                r#"local value = """#,
                "value = value .. config.pic[idx][index]",
                REPEATED_SELF_ASSIGNMENT_STEPS,
            ),
            (
                "add",
                "local value = 0",
                "value = value + config.pic[idx][index]",
                REPEATED_SELF_ASSIGNMENT_VARIANT_STEPS,
            ),
            (
                "parenthesized concat",
                r#"local value = """#,
                "value = (value .. config.pic[idx][index])",
                REPEATED_SELF_ASSIGNMENT_VARIANT_STEPS,
            ),
            (
                "unary",
                "local value = 0",
                "value = -(value + config.pic[idx][index])",
                REPEATED_SELF_ASSIGNMENT_VARIANT_STEPS,
            ),
            (
                "comparison",
                "local value = true",
                "value = value == config.pic[idx][index]",
                REPEATED_SELF_ASSIGNMENT_VARIANT_STEPS,
            ),
        ];

        for (_, init, assignment, steps) in cases {
            let mut ws = VirtualWorkspace::new();
            let repeated_assignments = format!("{assignment}\n").repeat(steps);
            let block = format!(
                r#"
            function f(config, idx, index)
                {init}
                {repeated_assignments}
                return value
            end
            "#
            );

            ws.def(&block);
        }
    }

    #[test]
    #[timeout(5000)]
    fn test_issue_1116_generic_call_index_replay_builds_semantic_model() {
        let mut ws = VirtualWorkspace::new();
        let repeated_assignments =
            "value = id(value .. config.pic[idx][index])\n".repeat(REPEATED_SELF_ASSIGNMENT_STEPS);
        let block = format!(
            r#"
        ---@generic T
        ---@param value T
        ---@return T
        local function id(value)
            return value
        end

        function f(config, idx, index)
            local value
            {repeated_assignments}
            return value
        end
        "#
        );

        ws.def(&block);
    }

    #[test]
    fn test_binary_assignment_infer_error_keeps_previous_type() {
        let mut ws = VirtualWorkspace::new();
        ws.def(
            r#"
        local value = "prior"
        value = config.pic + 1
        after_assign = value
        "#,
        );

        let after_assign = ws.expr_ty("after_assign");
        assert_eq!(ws.humanize_type(after_assign), "string");
    }

    #[test]
    fn test_eq_uses_branch_narrowed_rhs_ref_type() {
        let mut ws = VirtualWorkspace::new();

        ws.def(
            r#"
            local x ---@type string|integer
            local y ---@type string|integer

            if type(y) ~= "string" then
                return
            end

            if x == y then
                after_guard = x
            end
            "#,
        );

        assert_eq!(ws.expr_ty("after_guard"), ws.ty("string"));
    }

    #[test]
    fn test_eq_uses_branch_narrowed_rhs_index_type() {
        let mut ws = VirtualWorkspace::new();

        ws.def(
            r#"
            ---@class Foo
            ---@field kind "foo"

            ---@class Bar
            ---@field kind "bar"

            local x ---@type "foo"|"bar"
            local y ---@type Foo|Bar

            if y.kind == "foo" then
                if x == y.kind then
                    after_guard = x
                end
            end
            "#,
        );

        let after_guard = ws.expr_ty("after_guard");
        assert_eq!(ws.humanize_type(after_guard), r#""foo""#);
    }

    #[test]
    fn test_initializer_uses_branch_narrowed_dynamic_key() {
        let mut ws = VirtualWorkspace::new();

        ws.def(
            r#"
            ---@class T
            ---@field foo string
            ---@field bar integer

            local t ---@type T
            local key ---@type "foo"|"bar"

            if true then
                key = "foo"
                local value = t[key]
                after_guard = value
            end
            "#,
        );

        assert_eq!(ws.expr_ty("after_guard"), ws.ty("string"));
    }

    #[test]
    fn test_eq_uses_branch_narrowed_dynamic_rhs_key() {
        let mut ws = VirtualWorkspace::new();

        ws.def(
            r#"
            ---@class T
            ---@field foo string
            ---@field bar integer

            local t ---@type T
            local key ---@type "foo"|"bar"
            local x ---@type string|integer

            key = "foo"
            if x == t[key] then
                after_guard = x
            end
            "#,
        );

        assert_eq!(ws.expr_ty("after_guard"), ws.ty("string"));
    }

    #[test]
    fn test_field_literal_eq_uses_branch_narrowed_dynamic_key() {
        let mut ws = VirtualWorkspace::new();

        ws.def(
            r#"
            ---@class Foo
            ---@field kind "foo"
            ---@field value_key string
            ---@field value string

            ---@class Bar
            ---@field kind "bar"
            ---@field value_key "foo"
            ---@field value integer

            local obj ---@type Foo|Bar
            local key ---@type "kind"|"value_key"

            key = "kind"
            if obj[key] == "foo" then
                after_guard = obj.value
            end
            "#,
        );

        assert_eq!(ws.expr_ty("after_guard"), ws.ty("string"));
    }

    #[test]
    fn test_field_truthy_uses_branch_narrowed_dynamic_key() {
        let mut ws = VirtualWorkspace::new();

        ws.def(
            r#"
            ---@class Present
            ---@field present true
            ---@field other true
            ---@field value string

            ---@class Missing
            ---@field present false?
            ---@field other true
            ---@field value integer

            local obj ---@type Present|Missing
            local key ---@type "present"|"other"

            key = "present"
            if obj[key] then
                after_guard = obj.value
            end
            "#,
        );

        assert_eq!(ws.expr_ty("after_guard"), ws.ty("string"));
    }

    #[test]
    fn test_stacked_dynamic_field_truthy_guards_build_semantic_model() {
        let mut ws = VirtualWorkspace::new();
        let repeated_guards = "if not obj[key] then return end\n".repeat(STACKED_TYPE_GUARDS);
        let block = format!(
            r#"
            ---@class PresentDynamic
            ---@field present true
            ---@field other true
            ---@field value string

            ---@class MissingDynamic
            ---@field present false?
            ---@field other true
            ---@field value integer

            local obj ---@type PresentDynamic|MissingDynamic
            local key ---@type "present"|"other"

            key = "present"
            {repeated_guards}
            after_guard = obj.value
            "#,
        );

        ws.def(&block);
        assert_eq!(ws.expr_ty("after_guard"), ws.ty("string"));
    }

    #[test]
    fn test_field_literal_eq_uses_branch_narrowed_dynamic_key_index_dependency() {
        let mut ws = VirtualWorkspace::new();

        ws.def(
            r#"
            ---@class FooIndexKey
            ---@field kind "foo"
            ---@field value_key string
            ---@field value string

            ---@class BarIndexKey
            ---@field kind "bar"
            ---@field value_key "foo"
            ---@field value integer

            local obj ---@type FooIndexKey|BarIndexKey
            local keys = { "kind", "value_key" }
            local slot ---@type 1|2

            slot = 1
            if obj[keys[slot]] == "foo" then
                after_guard = obj.value
            end
            "#,
        );

        assert_eq!(ws.expr_ty("after_guard"), ws.ty("string"));
    }

    #[test]
    fn test_assignment_after_pending_return_cast_guard_drops_branch_narrowing() {
        let mut ws = VirtualWorkspace::new();

        ws.def(
            r#"
            ---@class Creature

            ---@class Player: Creature

            ---@class Monster: Creature

            ---@param creature Creature
            ---@return boolean
            ---@return_cast creature Player else Monster
            local function is_player(creature)
                return true
            end

            local creature ---@type Creature
            local next_creature ---@type Creature

            if not is_player(creature) then
                return
            end

            before_assign = creature
            creature = next_creature
            after_assign = creature
            "#,
        );

        assert_eq!(ws.expr_ty("before_assign"), ws.ty("Player"));
        assert_eq!(ws.expr_ty("after_assign"), ws.ty("Creature"));
    }

    #[test]
    fn test_assignment_after_binary_call_guard_eq_false_drops_branch_narrowing() {
        let mut ws = VirtualWorkspace::new();

        ws.def(
            r#"
            ---@generic T
            ---@param inst any
            ---@param type `T`
            ---@return TypeGuard<T>
            local function instance_of(inst, type)
                return true
            end

            local value ---@type string|integer|boolean
            local next_value ---@type string|integer|boolean

            if instance_of(value, 'string') == false then
                return
            end

            before_assign = value
            value = next_value
            after_assign = value
            "#,
        );

        assert_eq!(ws.expr_ty("before_assign"), ws.ty("string"));
        assert_eq!(ws.expr_ty("after_assign"), ws.ty("string|integer|boolean"));
    }

    #[test]
    fn test_assignment_after_mixed_eager_and_pending_guards_drops_branch_narrowing() {
        let mut ws = VirtualWorkspace::new();

        ws.def(
            r#"
            ---@class Player
            ---@field kind "player"

            ---@class Monster
            ---@field kind "monster"

            ---@param creature Player|Monster
            ---@return boolean
            ---@return_cast creature Player else Monster
            local function is_player(creature)
                return true
            end

            local creature ---@type Player|Monster
            local next_creature ---@type Player|Monster

            if creature.kind ~= "player" then
                return
            end

            if not is_player(creature) then
                return
            end

            before_assign = creature
            creature = next_creature
            after_assign = creature
            "#,
        );

        assert_eq!(ws.expr_ty("before_assign"), ws.ty("Player"));
        assert_eq!(ws.expr_ty("after_assign"), ws.ty("Player|Monster"));
    }

    #[test]
    fn test_assignment_missing_rhs_slot_drops_branch_narrowing() {
        let mut ws = VirtualWorkspace::new();

        ws.def(
            r#"
            local cond ---@type boolean
            local y = cond and "s" or 1

            if type(y) == "string" then
                local x
                x, y = 1
                after_assign = y
            end
            "#,
        );

        assert_eq!(ws.expr_ty("after_assign"), ws.ty("nil"));
    }

    #[test]
    fn test_assignment_exhausted_return_slot_drops_branch_narrowing() {
        let mut ws = VirtualWorkspace::new();

        ws.def(
            r#"
            ---@return string
            local function one()
            end

            local cond ---@type boolean
            local y = cond and "s" or 1

            if type(y) == "string" then
                local x
                x, y = one()
                after_assign = y
            end
            "#,
        );

        assert_eq!(ws.expr_ty("after_assign"), ws.ty("nil"));
    }

    #[test]
    fn test_assignment_from_nullable_union_keeps_rhs_members() {
        let mut ws = VirtualWorkspace::new();

        ws.def(
            r#"
            local x ---@type string?
            local y ---@type number?

            if x then
                x = y
                after_assign = x
            end
            "#,
        );

        assert_eq!(ws.expr_ty("after_assign"), ws.ty("number?"));
    }

    #[test]
    fn test_enum_flag_bitop_assignment_keeps_declared_field_type() {
        let mut ws = VirtualWorkspace::new();

        ws.def(
            r#"
            ---@enum SubscriberFlags
            local SubscriberFlags = {
                Tracking = 1 << 0
            }

            ---@class Subscriber
            ---@field flags SubscriberFlags

            ---@type Subscriber
            local subscriber

            subscriber.flags = subscriber.flags & ~SubscriberFlags.Tracking
            after_bitop = subscriber.flags
            "#,
        );

        assert_eq!(ws.expr_ty("after_bitop"), ws.ty("SubscriberFlags"));
    }

    #[test]
    fn test_index_expr_replay_keeps_literal_field_narrowing() {
        let mut ws = VirtualWorkspace::new();

        ws.def(
            r#"
            ---@class T
            ---@field x "foo"|"bar"

            local t ---@type T
            local x ---@type "foo"|"bar"

            if t.x == "foo" then
                if x == t.x then
                    after_guard = x
                end
            end
            "#,
        );

        let after_guard = ws.expr_ty("after_guard");
        assert_eq!(ws.humanize_type(after_guard), r#""foo""#);
    }

    #[test]
    fn test_assignment_from_partially_overlapping_union_keeps_rhs_members() {
        let mut ws = VirtualWorkspace::new();

        ws.def(
            r#"
            local x ---@type string|number
            local y ---@type integer|string

            if x == 1 then
                x = y
                after_assign = x
            end
            "#,
        );

        assert_eq!(ws.expr_ty("after_assign"), ws.ty("integer|string"));
    }

    #[test]
    fn test_empty_table_fallback_assignment_keeps_indexed_table_type() {
        let mut ws = VirtualWorkspace::new();

        ws.def(
            r#"
            ---@type table<int, table<int, table>>
            local archiveCache = {}

            local playerCache = archiveCache[0]
            if not playerCache then
                playerCache = {}
            end

            A = playerCache
            "#,
        );

        let actual = ws.expr_ty("A");
        assert_eq!(ws.humanize_type(actual), "table<integer,table>");
    }

    #[test]
    fn test_empty_table_fallback_assignment_keeps_nullable_table_type() {
        let mut ws = VirtualWorkspace::new();

        ws.def(
            r#"
            local playerCache ---@type table<int, table>?
            if not playerCache then
                playerCache = {}
            end

            A = playerCache
            "#,
        );

        let actual = ws.expr_ty("A");
        assert_eq!(ws.humanize_type(actual), "table<integer,table>");
    }

    #[test]
    fn test_empty_table_nil_guard_does_not_drop_false_slot_type() {
        let mut ws = VirtualWorkspace::new();

        ws.def(
            r#"
            local playerCache ---@type table<int, table>|false
            if playerCache == nil then
                playerCache = {}
            end

            A = playerCache
            "#,
        );

        let actual = ws.expr_ty("A");
        assert_eq!(
            ws.humanize_type_detailed(actual),
            "(table<integer,table>|false)"
        );
    }

    #[test]
    fn test_partial_table_reassignment_preserves_branch_narrowing() {
        let mut ws = VirtualWorkspace::new();

        ws.def(
            r#"
            ---@class Foo
            ---@field kind "foo"
            ---@field a integer

            ---@class Bar
            ---@field kind "bar"
            ---@field b integer

            local x ---@type Foo|Bar

            if x.kind == "foo" then
                x = {}
                x.kind = "foo"
                x.a = 1
                after_assign = x
            end
            "#,
        );

        assert_eq!(ws.expr_ty("after_assign"), ws.ty("Foo"));
    }

    #[test]
    fn test_partial_table_reassignment_with_discriminant_preserves_branch_narrowing() {
        let mut ws = VirtualWorkspace::new();

        ws.def(
            r#"
            ---@class Foo
            ---@field kind "foo"
            ---@field a integer

            ---@class Bar
            ---@field kind "bar"
            ---@field b integer

            local x ---@type Foo|Bar

            if x.kind == "foo" then
                x = { kind = "foo" }
                x.a = 1
                after_assign = x
            end
            "#,
        );

        assert_eq!(ws.expr_ty("after_assign"), ws.ty("Foo"));
    }

    #[test]
    fn test_exact_string_reassignment_preserves_literal_narrowing() {
        let mut ws = VirtualWorkspace::new();

        ws.def(
            r#"
            local x ---@type string|number

            if x == 1 then
                x = "a"
                after_assign = x
            end
            "#,
        );

        let after_assign = ws.expr_ty("after_assign");
        assert_eq!(ws.humanize_type(after_assign), r#""a""#);
    }

    #[test]
    fn test_assignment_from_broad_string_drops_literal_branch_narrowing() {
        let mut ws = VirtualWorkspace::new();

        ws.def(
            r#"
            local x ---@type "a"|boolean
            local y ---@type string

            if x == "a" then
                x = y
                after_assign = x
            end
            "#,
        );

        assert_eq!(ws.expr_ty("after_assign"), ws.ty("string"));
    }

    #[test]
    fn test_partial_table_reassignment_with_conflicting_discriminant_drops_branch_narrowing() {
        let mut ws = VirtualWorkspace::new();

        ws.def(
            r#"
            ---@class Foo
            ---@field kind "foo"
            ---@field a integer

            ---@class Bar
            ---@field kind "bar"
            ---@field b integer

            local x ---@type Foo|Bar

            if x.kind == "foo" then
                x = { kind = "bar" }
                after_assign = x
            end
            "#,
        );

        assert_eq!(ws.expr_ty("after_assign"), ws.ty("Foo|Bar"));
    }

    #[test]
    fn test_issue_1048() {
        let mut ws = VirtualWorkspace::new();

        ws.def(
            r#"
            --- @alias RunMode 'run'|'skip'

            --- @class Suite
            --- @field result string?
            --- @field mode   RunMode

            --- @param a string
            function TestSuite(a) end
            "#,
        );
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::ParamTypeMismatch,
            r#"
            --- @type Suite
            local suite

            suite.result = 'a'
            if suite.mode == "run" then
                TestSuite(suite.result)
            end
        "#,
        ));
    }

    #[test]
    fn test_discriminant_narrowed_sibling_field_keeps_prior_assignment_flow() {
        let mut ws = VirtualWorkspace::new();

        ws.def(
            r#"
            ---@class A
            ---@field type "point"
            ---@field handle string?

            ---@class B
            ---@field type "unit"
            ---@field handle integer?

            ---@param a string
            function testA(a) end
            "#,
        );
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::ParamTypeMismatch,
            r#"
                ---@param target A | B
                function test(target)
                    target.handle = "ready"
                    if target.type == "point" then
                        testA(target.handle)
                    end
                end
            "#,
        ));
    }

    #[test]
    fn test_discriminant_narrowed_sibling_field_keeps_prior_truthiness_flow() {
        let mut ws = VirtualWorkspace::new();

        ws.def(
            r#"
            ---@class A
            ---@field type "point"
            ---@field handle string?

            ---@class B
            ---@field type "unit"
            ---@field handle integer?

            ---@param a string
            function testA(a) end
            "#,
        );
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::ParamTypeMismatch,
            r#"
                ---@param target A | B
                function test(target)
                    if target.handle then
                        if target.type == "point" then
                            testA(target.handle)
                        end
                    end
                end
            "#,
        ));
    }

    #[test]
    fn test_discriminant_narrowed_sibling_field_keeps_prior_nil_guard_flow() {
        let mut ws = VirtualWorkspace::new();

        ws.def(
            r#"
            ---@class A
            ---@field type "point"
            ---@field handle string?

            ---@class B
            ---@field type "unit"
            ---@field handle integer?

            ---@param a string
            function testA(a) end
            "#,
        );
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::ParamTypeMismatch,
            r#"
                ---@param target A | B
                function test(target)
                    if target.handle ~= nil then
                        if target.type == "point" then
                            testA(target.handle)
                        end
                    end
                end
            "#,
        ));
    }

    #[test]
    fn test_discriminant_narrowed_sibling_field_keeps_prior_literal_guard_flow() {
        let mut ws = VirtualWorkspace::new();

        ws.def(
            r#"
            ---@class A
            ---@field type "point"
            ---@field handle string?

            ---@class B
            ---@field type "unit"
            ---@field handle integer?

            ---@param a string
            function testA(a) end
            "#,
        );
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::ParamTypeMismatch,
            r#"
                ---@param target A | B
                function test(target)
                    if target.handle == "ready" then
                        if target.type == "point" then
                            testA(target.handle)
                        end
                    end
                end
            "#,
        ));
    }

    #[test]
    fn test_discriminant_false_branch_all_members_match_is_never() {
        let mut ws = VirtualWorkspace::new();

        ws.def(
            r#"
            ---@class A
            ---@field kind "foo"

            ---@class B
            ---@field kind "foo"
            "#,
        );

        ws.def(
            r#"
                ---@param target A | B
                function test(target)
                    if target.kind ~= "foo" then
                        impossible = target
                    end
                end
            "#,
        );

        assert_eq!(ws.expr_ty("impossible"), ws.ty("never"));
    }

    #[test]
    fn test_discriminant_sibling_projection_preserves_missing_member_nil() {
        let mut ws = VirtualWorkspace::new();

        ws.def(
            r#"
            ---@class A
            ---@field type "point"
            ---@field handle string

            ---@class C
            ---@field type "point"

            ---@param a string
            function testA(a) end
            "#,
        );
        assert!(!ws.has_no_diagnostic(
            DiagnosticCode::ParamTypeMismatch,
            r#"
                ---@param target A | C
                function test(target)
                    if target.type == "point" then
                        testA(target.handle)
                    end
                end
            "#,
        ));
    }

    #[test]
    fn test_member_read_ignores_later_assignment() {
        let mut ws = VirtualWorkspace::new();
        ws.def(
            r#"
        ---@class MemberLater
        ---@field n? integer
        "#,
        );

        // A read of `t.n` before `t.n = 5` must still see the declared `integer?`, not the later `5`.
        assert!(!ws.has_no_diagnostic(
            DiagnosticCode::AssignTypeMismatch,
            r#"
        ---@param t MemberLater
        local function f(t)
            ---@type 5
            local _d = t.n
            t.n = 5
        end
        "#,
        ));

        // Same through a local alias read after the assignment: `go` was bound before it.
        assert!(!ws.has_no_diagnostic(
            DiagnosticCode::AssignTypeMismatch,
            r#"
        ---@param t MemberLater
        local function f(t)
            local go = t.n
            t.n = 5
            ---@type 5
            local _d = go
        end
        "#,
        ));
    }

    #[test]
    fn test_runtime_member_read_before_its_write_keeps_declared_field() {
        let mut ws = VirtualWorkspace::new();
        let mut emmyrc = ws.get_emmyrc();
        emmyrc.strict.array_index = true;
        ws.update_emmyrc(emmyrc);
        ws.def(
            r#"
        ---@class EntryContainer
        ---@field items string[]
        "#,
        );
        // `t.items[1] = nil` comes later: before it, the element is the declared `string?`, not
        // the later write's `nil`, with or without an earlier exit on the path.
        let file = ws.def(
            r#"
        ---@param t EntryContainer
        local function plain(t)
            local before = t.items[1]
            print(before)
            t.items[1] = nil
        end
        ---@param t EntryContainer
        ---@param flag boolean
        local function after_exit(t, flag)
            if flag then return end
            local before_guarded = t.items[1]
            print(before_guarded)
            t.items[1] = nil
        end
        "#,
        );
        let ty = |name| ws.humanize_type(last_name_expr_type(&ws, file, name));
        assert_eq!([ty("before"), ty("before_guarded")], ["string?", "string?"]);
    }

    #[test]
    fn test_global_field_read_before_later_assignment() {
        let mut ws = VirtualWorkspace::new_with_init_std_lib();
        ws.def(
            r#"
            ---@class GReadFirst
            ---@field x string
            GReadFirst = {}
            "#,
        );
        ws.def(
            r#"
            function read()
                B = GReadFirst.x
                GReadFirst.x = 1
            end
            "#,
        );
        let ty = ws.expr_ty("B");
        assert_eq!(ws.humanize_type(ty), "string");
    }

    #[test]
    fn test_runtime_member_read_sees_every_write_to_the_field() {
        // Each `s.desc = v` is its own runtime member. A read takes its type from all of them
        // along the path (and from the declared field where none ran), not from the first one.
        let mut ws = VirtualWorkspace::new_with_init_std_lib();
        let file = ws.def(
            r#"
            ---@class RtS
            ---@field desc? string

            ---@param c boolean
            ---@param s RtS
            local function cond(c, s)
                if c then s.desc = "x" end
                local skipped = s.desc
                print(skipped)
            end
            ---@param s RtS
            local function nil_last(s)
                s.desc = "x"
                s.desc = nil
                local last_nil = s.desc
                print(last_nil)
            end
            ---@param s RtS
            local function str_last(s)
                s.desc = nil
                s.desc = "x"
                local last_str = s.desc
                print(last_str)
            end
            ---@param c boolean
            ---@param s RtS
            local function both(c, s)
                if c then s.desc = "x" else s.desc = nil end
                local either = s.desc
                print(either)
            end
            ---@param s RtS
            local function untouched(s)
                local declared = s.desc
                print(declared)
            end
            cond(true, {})
            nil_last({})
            str_last({})
            both(true, {})
            untouched({})
            "#,
        );
        let ty = |name| ws.humanize_type(last_name_expr_type(&ws, file, name));
        assert_eq!(
            [
                ty("skipped"),
                ty("last_nil"),
                ty("last_str"),
                ty("either"),
                ty("declared")
            ],
            ["string?", "nil", "string", "string?", "string?"]
        );
    }

    #[test]
    fn test_runtime_member_read_takes_the_latest_write_in_straight_line_code() {
        // No condition in the file: the read seeks the latest write directly, and that must be
        // the latest write to the field, whichever runtime member it made.
        let mut ws = VirtualWorkspace::new_with_init_std_lib();
        let file = ws.def(
            r#"
            ---@class RtLine
            ---@field desc? string

            ---@param s RtLine
            local function nil_last(s)
                s.desc = "x"
                s.desc = nil
                local last_nil = s.desc
                print(last_nil)
            end
            ---@param s RtLine
            local function str_last(s)
                s.desc = nil
                s.desc = "x"
                local last_str = s.desc
                print(last_str)
            end
            nil_last({})
            str_last({})
            "#,
        );
        let ty = |name| ws.humanize_type(last_name_expr_type(&ws, file, name));
        assert_eq!([ty("last_nil"), ty("last_str")], ["nil", "string"]);
    }

    #[test]
    fn test_field_written_in_another_method_reads_its_declared_type() {
        // `invalidate` writes nil; in `get`, where no write ran, the read holds the declared field.
        let mut ws = VirtualWorkspace::new_with_init_std_lib();
        let file = ws.def(
            r#"
            ---@class RtEntry
            ---@field text? string[]
            local RtEntry = {}

            function RtEntry:invalidate()
                self.text = nil
            end

            function RtEntry:get()
                local text = self.text
                print(text)
            end

            ---@param run fun(cb: fun())
            function RtEntry:later(run)
                self.text = {}
                run(function()
                    local in_callback = self.text
                    print(in_callback)
                end)
            end
            "#,
        );
        assert_eq!(
            ws.humanize_type(last_name_expr_type(&ws, file, "text")),
            "string[]?"
        );
        // The callback is made after the enclosing method's write: it reads what was set.
        let in_callback = last_name_expr_type(&ws, file, "in_callback");
        assert!(!in_callback.is_nullable(), "{in_callback:?}");
    }

    #[test]
    fn test_negated_member_guard_narrows_the_member_trace() {
        // `if not t.x then t.x = v end`: the path skipping the write passed `not t.x` false.
        let mut ws = VirtualWorkspace::new_with_init_std_lib();
        let file = ws.def(
            r#"
            ---@class NgCtx
            ---@field path string

            ---@class NgOpt
            ---@field ctx NgCtx?

            ---@param opt NgOpt
            local function get(opt)
                if not opt.ctx then
                    opt.ctx = { path = "" }
                end
                local ctx = opt.ctx
                print(ctx)
            end
            "#,
        );
        let ctx = last_name_expr_type(&ws, file, "ctx");
        assert!(!ctx.is_nullable(), "{}", ws.humanize_type(ctx.clone()));
    }

    #[test]
    fn test_member_test_narrows_a_member_owner() {
        // `if a.t.k then` drops the components of `a.t` without `k`, as `if t.k then` does on a
        // local (snacks `notifier.lua`: `notif.layout = notif.win:size()` on one path).
        let mut ws = VirtualWorkspace::new_with_init_std_lib();
        let file = ws.def(
            r#"
            ---@class MoTop
            ---@field top? number
            ---@class MoHeight
            ---@field height number
            ---@class MoN
            ---@field layout MoTop

            ---@param a MoN
            ---@param c boolean
            ---@param h MoHeight
            local function f(a, c, h)
                if c then
                    a.layout = h
                end
                local local_owner = a.layout
                if local_owner.top then
                    local control = local_owner
                    print(control)
                end
                if a.layout.top then
                    local guarded = a.layout
                    print(guarded)
                end
                if not a.layout.top then
                else
                    local negated = a.layout
                    print(negated)
                end
            end
            "#,
        );
        let ty = |name| ws.humanize_type(last_name_expr_type(&ws, file, name));
        assert_eq!(ty("control"), "MoTop");
        assert_eq!(
            [ty("guarded"), ty("negated")],
            [ty("control"), ty("control")]
        );
    }

    #[test]
    fn test_member_read_after_owner_reassignment_reads_the_new_owner() {
        // `y = { ... }` replaces the owner of `y.h`: the read takes the field of what `y` holds on
        // each path, not the first literal's field.
        let mut ws = VirtualWorkspace::new_with_init_std_lib();
        let file = ws.def(
            r#"
            ---@param c boolean
            local function branch(c)
                local y = { h = nil }
                if c then y = { h = 'x' } end
                local branched = y.h
                print(branched)
            end
            local function straight()
                local z = { h = 1 }
                z = { h = 'x' }
                local replaced = z.h
                print(replaced)
            end
            ---@param c boolean
            local function kept(c)
                local w = { h = 1 }
                if c then w = { h = 'x' } end
                local both = w.h
                print(both)
            end
            branch(true)
            straight()
            kept(true)
            "#,
        );
        let ty = |name| ws.humanize_type(last_name_expr_type(&ws, file, name));
        assert_eq!(
            [ty("branched"), ty("replaced"), ty("both")],
            ["\"x\"?", "\"x\"", "(\"x\"|1)"]
        );
    }

    #[test]
    fn test_method_read_does_not_start_before_a_chunk_level_definition() {
        // `function M:expand()` is defined at chunk level, after `children` in the file, but the
        // body of `children` runs later: its read must not start from the inherited `expand?`.
        let mut ws = VirtualWorkspace::new_with_init_std_lib();
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::NeedCheckNil,
            r#"
            ---@class GBase
            ---@field expand? fun(self: GBase): integer

            ---@class GNode: GBase
            local M = {}

            function M:children()
                return self:expand() + 1
            end

            function M:expand()
                return 1
            end
            return M
            "#,
        ));
    }

    #[test]
    fn test_read_before_a_write_to_an_undeclared_member_is_not_nil() {
        // `args` is untyped, so the VM reads the undeclared `args[1]` as a bare `nil`: that is
        // no field type to start from before the later `args[1] = missing`.
        let mut ws = VirtualWorkspace::new_with_init_std_lib();
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::AssignTypeMismatch,
            r#"
            local function holes(args, arr)
                local length = args[1]
                if length == nil then
                    length = 0
                    for i in pairs(arr) do
                        if type(i) == "number" then
                            length = i
                        end
                    end
                end
                local missing
                for i = 1, length do
                end
                args[1] = missing
            end
            return holes
            "#,
        ));
    }

    #[test]
    fn test_a_params_member_is_any_before_its_first_write() {
        // The caller's table may or may not have `m`: the later write says nothing about it (#131).
        for (params, read, write) in [
            ("o", "o.m", "o.m = function() return got and got() end"),
            ("o", "o.m", "o.m = 1"),
            ("o", "o.m", "o.m = {}"),
            ("self", "self.args.m", "self.args.m = function() end"),
        ] {
            let mut ws = VirtualWorkspace::new();
            let source = format!(
                r#"
                local function wrap({params})
                    local got = {read}
                    Before = got
                    if got then {write} end
                end
                return wrap
                "#
            );
            assert!(
                ws.has_no_diagnostic(DiagnosticCode::UnnecessaryIf, &source),
                "{write}"
            );
            ws.def(&source);
            let before = ws.expr_ty("Before");
            assert_eq!(ws.humanize_type(before), "any", "{write}");
        }
        // An assignment's target is that member too: its own value does not bind it (LazyVim
        // `single_import`, whose class is not in the workspace).
        let mut ws = VirtualWorkspace::new();
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::AssignTypeMismatch,
            r#"
            local function import(spec)
                local name = spec.import
                if type(name) ~= "string" then return end
                spec.name = name
                spec.import = function() return name end
            end
            return import
            "#,
        ));
        // Controls: a write on the way decides the read, and so does the param's declared field.
        let mut ws = VirtualWorkspace::new();
        ws.def(
            r#"
            ---@class C
            ---@field m? string

            local function written(o)
                o.m = 1
                After = o.m
            end

            ---@param o C
            local function declared(o)
                Declared = o.m
                o.m = "x"
            end
            return { written, declared }
            "#,
        );
        let after = ws.expr_ty("After");
        assert_eq!(ws.humanize_type(after), "1");
        let declared = ws.expr_ty("Declared");
        assert_eq!(ws.humanize_type(declared), "string?");
    }

    #[test]
    fn test_a_local_helper_that_only_throws_ends_its_branch() {
        let source = |helpers: &str| {
            format!(
                r#"
                {helpers}
                ---@param v string?
                local function guard(v)
                    if not v then fail("x") end
                    print(v:len())
                end
                local function find(v)
                    for _, x in ipairs(v) do
                        if x then return {{ n = 1 }} end
                    end
                    fail("none")
                end
                local function use(v)
                    print(find(v).n)
                end
                return {{ guard, find, use }}
                "#
            )
        };
        let mut ws = VirtualWorkspace::new_with_init_std_lib();
        for helpers in [
            "local function fail(m) error(m) end",
            "local fail = function(m) error(m, 2) end",
            "local function fail(m) if m then error(m) else error('?') end end",
            "local function throw(m) error(m) end\nlocal function fail(m) throw(m) end",
        ] {
            assert!(
                ws.has_no_diagnostic(DiagnosticCode::NeedCheckNil, &source(helpers)),
                "{helpers}"
            );
        }
        // Controls: helpers that may come back, or that are not what the call runs.
        for helpers in [
            "local function fail(m) print(m) end",
            "local function fail(m) if m then error(m) end end",
            "local function fail(m) if m == 1 then return end error(m) end",
            "local function fail(m) error(m) end\nfail = print",
            "local function fail(m) fail(m) end",
            "local function fail(m) pcall(error, m) end",
            "local function fail(m) local f = function() error(m) end return f end",
        ] {
            assert!(
                !ws.has_no_diagnostic(DiagnosticCode::NeedCheckNil, &source(helpers)),
                "{helpers}"
            );
        }
    }

    #[test]
    fn test_an_or_default_does_not_prove_a_field_missing() {
        let mut ws = VirtualWorkspace::new_with_init_std_lib();
        for source in [
            "local function f(o)\n  local s = o.s or {}\n  s.c = 1\n  print(s.x.y)\nend\nreturn f",
            "local function f(o)\n  o.s = o.s or {}\n  o.s.c = 1\n  print(o.s.x.y)\nend\nreturn f",
            "local function f(o)\n  o.s = o.s or { k = 1 }\n  print(o.s.x.y)\nend\nreturn f",
            "local function f(o)\n  local s = (o.s) or ({ k = 1 })\n  print(s.x.y)\nend\nreturn f",
            "local function f(o)\n  local s = o or { sub = { k = 1 } }\n  print(s.sub.x.y)\nend\nreturn f",
        ] {
            assert!(
                ws.has_no_diagnostic(DiagnosticCode::NeedCheckNil, source),
                "{source}"
            );
        }
    }

    /// A truthy member proves that its owner is there, also when the owner is an open table.
    #[test]
    fn test_a_truthy_member_rules_out_a_nil_owner() {
        let mut ws = VirtualWorkspace::new_with_init_std_lib();
        for location in ["MoLoc", "{ lnum?: integer, text?: string }"] {
            let source = |condition: &str| {
                format!(
                    "---@class MoLoc\n---@field lnum? integer\n---@field text? string\n\
                     ---@class MoMark\n---@field location? {location}\n\
                     ---@param mark MoMark\nlocal function f(mark)\n  \
                     ---@diagnostic disable-next-line: need-check-nil\n  \
                     if {condition} then\n    print(mark.location.text)\n  end\nend\nreturn f"
                )
            };
            for (condition, valid) in [
                ("mark.location.lnum", true),
                ("mark.location.extra", true),
                ("not mark.location", false),
            ] {
                assert_eq!(
                    ws.has_no_diagnostic(DiagnosticCode::NeedCheckNil, &source(condition)),
                    valid,
                    "{location}: {condition}"
                );
            }
        }
        // Nor can the owner be the function of `fun()|table` (nvim-lint's `assert(parser.on_chunk)`).
        let file = ws.def(
            "---@param parser (fun(s: string))|{ on_chunk: fun() }\nlocal function f(parser)\n  \
             if parser.on_chunk then\n    local checked = parser\n    print(checked)\n  end\nend\nreturn f",
        );
        let checked = ws.humanize_type(last_name_expr_type(&ws, file, "checked"));
        assert!(!checked.contains('|'), "{checked}");
    }

    #[test]
    fn test_wrapping_an_optional_callback_reads_it_before_the_wrapper() {
        // `self.args.on_exit = function() end` assigns a function: a state change like any other
        // write, so the read before it is not that function (lualine `utils/job.lua`).
        let mut ws = VirtualWorkspace::new_with_init_std_lib();
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::UnnecessaryIf,
            r#"
            local Job = {
                wrap_on_exit = function(self)
                    local original_cb = self.args.on_exit
                    if original_cb then
                        self.args.on_exit = function()
                            return original_cb()
                        end
                    end
                end,
            }
            return Job
            "#,
        ));
    }

    #[test]
    fn test_a_nested_function_reads_the_field_not_a_later_write_in_its_parent() {
        // `f` and `s` can run before the conditional write, so they read the declared `name?`. Main
        // took the write's value in both when the write carries `---@type` (a plain write reads the
        // field);
        // a rule that kept the write's value for reads in the writing function's closures did too
        // (tuis `uis/*.lua`: `assert(ctx.state)` in `refresh`, a mount-only `ctx.state = …`).
        let mut ws = VirtualWorkspace::new_with_init_std_lib();
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::UnnecessaryAssert,
            r#"
            ---@class Ctx
            ---@field name? string

            ---@param ctx Ctx
            ---@param c boolean
            local function App(ctx, c)
                local function f()
                    return assert(ctx.name)
                end
                if c then
                    ctx.name = "x" ---@type string
                end
                return f
            end

            ---@param ctx Ctx
            ---@param c boolean
            local function Straight(ctx, c)
                local s = assert(ctx.name)
                if c then
                    ctx.name = "x" ---@type string
                end
                return s
            end
            return { App, Straight }
            "#,
        ));
    }

    #[test]
    fn test_table_literal_union_missing_member_keeps_components_on_truthy_guard() {
        let mut ws = VirtualWorkspace::new();
        ws.def(
            r#"
            ---@param flag boolean
            local function pick(flag)
                local value = flag and { a = 1 } or { b = 2 }
                both = value
                if value.a then
                    kept = value
                end
            end
            "#,
        );
        assert_eq!(ws.expr_ty("kept"), ws.expr_ty("both"));
    }
}
