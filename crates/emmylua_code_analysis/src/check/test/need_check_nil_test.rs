#[cfg(test)]
mod test {
    use emmylua_parser::{LuaAstNode, LuaIndexExpr};
    use lsp_types::NumberOrString;
    use tokio_util::sync::CancellationToken;

    use crate::check::test::{check_source, check_source_with_std, count_by_code};
    use crate::{DiagnosticCode, FileId, LuaType, VirtualWorkspace};

    // 判空后的命名 cast 可以重新加入 nil, 成员投影不得再次使用旧 guard 将其移除.
    #[test]
    fn test_member_cast_restores_nil_after_guard() {
        for assignment in ["", "self.values = values"] {
            let diagnostics = check_source(&format!(
                r#"
                ---@class Holder
                ---@field values? table
                local M = {{}}
                ---@param values? table
                function M:read(values)
                    {assignment}
                    if not self.values then return end
                    ---@cast self.values +?
                    return self.values[1]
                end
                return M
                "#,
            ));
            assert_eq!(
                count_by_code(&diagnostics, DiagnosticCode::NeedCheckNil),
                1,
                "{assignment}: {diagnostics:#?}"
            );
        }
    }

    // 泛型字段最近写入的 nil 不能被接收者的声明类型覆盖.
    #[test]
    fn test_generic_member_write_preserves_nil() {
        let diagnostics = check_source(
            r#"
            ---@class Holder<T>
            ---@field value T
            local M = {}
            ---@param obj Holder<table>
            local function read(obj)
                ---@cast obj.value +?
                obj.value = nil
                return obj.value[1]
            end
            return M, read
            "#,
        );
        assert_eq!(
            count_by_code(&diagnostics, DiagnosticCode::NeedCheckNil),
            1,
            "{diagnostics:#?}"
        );
    }

    // 可选别名参与逻辑表达式时, 非空默认表应消除结果中的 nil.
    #[test]
    fn test_logical_alias_table_fallback_is_non_nil() {
        for (fallback, expected) in [("{}", 0), ("{ name = 'fallback' }", 0), ("nil", 1)] {
            let source = format!(
                r#"
                ---@param message table
                local function read(message)
                    local chat = type(message.chat) == 'table' and message.chat or nil
                    local sender = chat and chat.sender or {fallback}
                    return sender.name
                end
                return read
                "#,
            );
            let diagnostics = check_source(&source);
            assert_eq!(
                count_by_code(&diagnostics, DiagnosticCode::NeedCheckNil),
                expected,
                "{fallback}: {diagnostics:#?}"
            );
        }
    }

    // 当前方法的字段赋值应覆盖其他方法中的初始化, 同时保留当前方法的 nil 写入.
    #[test]
    fn test_member_assignment_uses_current_method_flow() {
        for (value, expected) in [("state", 0), ("nil", 1)] {
            let diagnostics = check_source(&format!(
                r#"
                ---@class State
                ---@field start fun(self: State)

                ---@class Holder
                ---@field state State
                local M = {{}}

                function M:init()
                    self.state = nil
                end

                ---@param state State
                function M:setup(state)
                    self.state = {value}
                    self.state:start()
                end
                return M
                "#,
            ));
            assert_eq!(
                count_by_code(&diagnostics, DiagnosticCode::NeedCheckNil),
                expected,
                "{value}: {diagnostics:#?}"
            );
        }
    }

    // 显式排除 nil 的行内 cast 应保护后续的成员访问.
    #[test]
    fn test_inline_cast_on_nullable_member_prefix() {
        let diagnostics = check_source(
            r#"
            ---@class Value
            ---@field read fun(self: Value, value: integer): integer

            ---@class Holder
            ---@field member? Value
            local Holder = {}

            function Holder:read()
                ---@diagnostic disable-next-line: undefined-field
                if not self.handle then
                    return
                end
                local value = self.member--[[@cast -?]]:read(1)
                self.member:read(2)
                return value
            end
            return Holder
            "#,
        );
        assert_eq!(
            count_by_code(&diagnostics, DiagnosticCode::NeedCheckNil),
            1,
            "{diagnostics:#?}"
        );
    }

    // 带类型标注的模块字典成员在动态索引时应保留值类型.
    #[test]
    fn test_annotated_member_dynamic_index() {
        let mut ws = VirtualWorkspace::new_with_init_std_lib();
        let expected = ws.ty("table<string, { value: integer }>");
        let file_id = ws.def(
            r#"
            local M = {}
            ---@type table<string, { value: integer }>
            M.trees = {}

            ---@param name string
            function M.remove(name)
                if M.trees[name] then
                    return M.trees[name].value
                end
            end
            return M
            "#,
        );
        let model = ws.analysis.semantic_model(file_id);
        let index = model
            .chunk()
            .expect("chunk")
            .descendants::<LuaIndexExpr>()
            .find(|index| index.syntax().text() == "M.trees")
            .expect("dictionary member");
        let member = model
            .resolve_member(&index)
            .and_then(|resolved| resolved.member_id)
            .expect("member declaration");
        assert_eq!(model.type_of_member(&member), Some(expected));
        let diagnostics = ws
            .analysis
            .diagnose_file(file_id, CancellationToken::new())
            .expect("diagnostics");
        assert!(
            diagnostics.iter().all(|diagnostic| diagnostic.code
                != Some(NumberOrString::String(
                    DiagnosticCode::NeedCheckNil.get_name().to_string()
                ))),
            "{diagnostics:#?}"
        );
    }

    #[track_caller]
    fn assert_nil_checks(ws: &VirtualWorkspace, file_id: FileId, expected: usize) {
        let diagnostics = ws
            .analysis
            .diagnose_file(file_id, CancellationToken::new())
            .unwrap();
        let code = Some(NumberOrString::String(
            DiagnosticCode::NeedCheckNil.get_name().to_string(),
        ));
        let actual = diagnostics.iter().filter(|d| d.code == code).count();
        assert_eq!(actual, expected, "{diagnostics:#?}");
    }

    #[track_caller]
    fn assert_nil_checks_at(ws: &VirtualWorkspace, file_id: FileId, expected: &[&str]) {
        let model = ws.analysis.semantic_model(file_id);
        let document = model.document_current().expect("test document");
        let diagnostics = ws
            .analysis
            .diagnose_file(file_id, CancellationToken::new())
            .expect("diagnostics");
        let code = Some(NumberOrString::String(
            DiagnosticCode::NeedCheckNil.get_name().to_string(),
        ));
        let mut ranges = diagnostics
            .iter()
            .filter(|d| d.code == code)
            .map(|d| document.to_rowan_range(d.range).expect("diagnostic range"))
            .collect::<Vec<_>>();
        ranges.sort_by_key(|range| range.start());
        let actual = ranges
            .into_iter()
            .map(|range| document.get_text_slice(range))
            .collect::<Vec<_>>();
        assert_eq!(actual, expected, "{diagnostics:#?}");
    }

    #[test]
    fn test_pairs_only_yields_stored_values() {
        let mut ws = VirtualWorkspace::new_with_init_std_lib();
        let file_id = ws.def(
            r#"
            ---@class Entry
            ---@field name string

            ---@param entries table<string, Entry?>
            ---@param key string
            local function read(entries, key)
                for _, entry in pairs(entries) do
                    visited = entry
                    print(entry.name)
                end

                local iterate = pairs
                for _, entry in iterate(entries) do
                    print(entry.name)
                end

                -- A lookup can still miss.
                print(entries[key].name)
            end
            "#,
        );
        assert_nil_checks_at(&ws, file_id, &["entries[key]"]);
        assert_eq!(ws.expr_ty("visited"), ws.ty("Entry"));
    }

    #[test]
    fn test_pairs_keeps_nil_from_custom_iterators() {
        let mut ws = VirtualWorkspace::new_with_init_std_lib();
        let file_id = ws.def(
            r#"
            ---@return integer?, { name: string }?
            local function step(_, previous)
                if not previous then return 1, nil end
                return nil, nil
            end

            for _, direct in step do
                print(direct.name)
            end

            ---@return fun(t: table, previous: integer?): integer?, { name: string }?
            ---@return table
            ---@return nil
            local function pairs(t)
                return step, t, nil
            end
            for _, shadowed in pairs({}) do
                print(shadowed.name)
            end
            "#,
        );
        assert_nil_checks_at(&ws, file_id, &["direct", "shadowed"]);
    }

    #[test]
    fn test_shadowed_next_and_ipairs_use_their_own_iterators() {
        let mut ws = VirtualWorkspace::new_with_init_std_lib();
        let file_id = ws.def(
            r#"
            ---@class Entries
            local mt = {}

            ---@return fun(): integer?, { name: string }
            function mt:__pairs() end

            ---@return fun(): integer?, { name: string }
            function mt:__ipairs() end

            ---@return integer?, { name: string }?
            local function step(_, previous)
                if not previous then return 1, nil end
                return nil, nil
            end

            ---@return fun(t: table, previous: integer?): integer?, { name: string }?
            ---@return table
            local function replacement(t)
                return step, t
            end

            local next = replacement
            local ipairs = replacement

            ---@param entries Entries
            local function read(entries)
                for _, by_next in next(entries) do
                    print(by_next.name)
                end
                for _, by_ipairs in ipairs(entries) do
                    print(by_ipairs.name)
                end
            end
            "#,
        );
        assert_nil_checks_at(&ws, file_id, &["by_next", "by_ipairs"]);
    }

    #[test]
    fn test_pairs_keeps_nil_from_metamethod() {
        let mut ws = VirtualWorkspace::new_with_init_std_lib();
        let file_id = ws.def(
            r#"
            local mt = {}

            ---@return integer?, { name: string }?
            local function step(_, previous)
                if not previous then return 1, nil end
                return nil, nil
            end

            ---@return fun(t: table, previous: integer?): integer?, { name: string }?
            ---@return table
            ---@return nil
            function mt:__pairs()
                return step, self, nil
            end

            for _, entry in pairs(setmetatable({}, mt)) do
                print(entry.name)
            end

            ---@type table<integer, { name: string }?>
            local entries = {}
            for _, inline in pairs(setmetatable(entries, mt)) do
                print(inline.name)
            end

            ---@type table<integer, { name: string }?>
            local assigned = setmetatable({}, mt)
            for _, initialized in pairs(assigned) do
                print(initialized.name)
            end

            ---@type table<integer, { name: string }?>
            local changed = {}
            for _, before_attachment in pairs(changed) do
                print(before_attachment.name)
            end

            setmetatable(changed, mt)
            for _, attached in pairs(changed) do
                print(attached.name)
            end

            ---@param values table<integer, { name: string }?>
            ---@param unknown_mt table
            local function read(values, unknown_mt)
                local decorated = setmetatable(values, mt)
                for _, forwarded in pairs(decorated) do
                    print(forwarded.name)
                end

                for _, unknown in pairs(setmetatable(values, unknown_mt)) do
                    print(unknown.name)
                end
            end
            "#,
        );
        assert_nil_checks_at(
            &ws,
            file_id,
            &[
                "entry",
                "inline",
                "initialized",
                "attached",
                "forwarded",
                "unknown",
            ],
        );
    }

    #[test]
    fn test_pairs_uses_the_metatables_stored_fields() {
        let mut ws = VirtualWorkspace::new_with_init_std_lib();
        let file_id = ws.def(
            r#"
            ---@class Entry
            ---@field name string

            local mt = setmetatable({}, {
                ---@return (fun(): (fun(): integer, Entry?))
                __index = function()
                    return function()
                        return function() return 1, nil end
                    end
                end,
            })

            ---@type table<integer, Entry>
            local entries = setmetatable({ { name = 'stored' } }, mt)
            for _, entry in pairs(entries) do
                print(entry.name)
            end
            "#,
        );
        assert_nil_checks_at(&ws, file_id, &[]);
    }

    #[test]
    fn test_pairs_metatable_follows_aliases_and_branches() {
        let mut ws = VirtualWorkspace::new_with_init_std_lib();
        let file_id = ws.def(
            r#"
            ---@return integer?, { name: string }?
            local function step(_, previous)
                if not previous then return 1, nil end
                return nil, nil
            end

            local mt = {}
            ---@return fun(t: table, previous: integer?): integer?, { name: string }?
            ---@return table
            ---@return nil
            function mt:__pairs()
                return step, self, nil
            end

            ---@param flag boolean
            local function read(flag)
                ---@type table<integer, { name: string }>
                local entries = { { name = "stored" } }
                local alias = entries
                local attach = setmetatable
                if flag then
                    assert(attach(alias, mt))
                    for _, attached in pairs(entries) do print(attached.name) end
                else
                    for _, plain in pairs(entries) do print(plain.name) end
                end

                for _, merged in pairs(entries) do print(merged.name) end

                setmetatable(alias, nil)
                for _, cleared in pairs(entries) do print(cleared.name) end

                if attach(alias, mt) then
                    for _, conditioned in pairs(entries) do print(conditioned.name) end
                end
            end
            "#,
        );
        assert_nil_checks_at(&ws, file_id, &["attached", "merged", "conditioned"]);
    }

    #[test]
    fn test_dynamic_index_uses_metatable_value() {
        let mut ws = VirtualWorkspace::new_with_init_std_lib();
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::NeedCheckNil,
            r#"
            local options = setmetatable({}, {
                __index = function() return { text = 'hello' } end,
            })
            local throwing = setmetatable({}, {
                __index = function(_, key)
                    if key == 1 then return { text = 'hello' } end
                    error('missing key')
                end,
            })
            ---@param index integer
            ---@param key string
            local function read(index, key)
                print(throwing[index].text)
                print(options[index].text)
                print(options[key].text)
                integer_value = options[index]
                string_value = options[key]
            end
            "#,
        ));
        assert!(matches!(
            ws.expr_ty("integer_value"),
            LuaType::TableConst(_)
        ));
        assert!(matches!(ws.expr_ty("string_value"), LuaType::TableConst(_)));
    }

    #[test]
    fn test_dynamic_index_on_recursive_option_accessor() {
        let mut ws = VirtualWorkspace::new_with_init_std_lib();
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::NeedCheckNil,
            r#"
            ---@param get fun(key: string): any
            local function new_options(get)
                return setmetatable({}, {
                    __index = function(_, key)
                        if type(key) == 'number' then return new_options(get) end
                        return get(key)
                    end,
                })
            end
            ---@param get fun(key: string): any
            ---@param index integer
            local function read(get, index)
                local options = new_options(get)
                print(options[index].text)
            end
            "#,
        ));
    }

    #[test]
    fn test_dynamic_index_keeps_possible_nil() {
        let mut ws = VirtualWorkspace::new_with_init_std_lib();
        let file_id = ws.def(
            r#"
            local options = setmetatable({}, {
                ---@return {text: string}?
                __index = function() return nil end,
            })
            local plain = { text = { text = 'hello' } }
            ---@param index integer
            ---@param key string
            local function read(index, key)
                print(options[index].text)
                print(options[key].text)
                print(plain[index].text)
                print(plain[key].text)
            end
            "#,
        );
        assert_nil_checks(&ws, file_id, 4);
    }

    #[test]
    fn test_dynamic_index_keeps_inferred_missing_returns() {
        let mut ws = VirtualWorkspace::new_with_init_std_lib();
        let file_id = ws.def(
            r#"
            local empty = setmetatable({}, { __index = function() end })
            local conditional = setmetatable({}, {
                __index = function(_, key)
                    if key == 1 then return { text = 'hello' } end
                end,
            })
            local bare = setmetatable({}, { __index = function() return end })
            local partial = setmetatable({}, {
                __index = function(_, key)
                    if key == 1 then return end
                    return { text = 'hello' }
                end,
            })
            local raw = setmetatable({}, {
                __index = function(self, key) return rawget(self, key) end,
            })
            ---@param index integer
            ---@param key string
            local function read(index, key)
                print(empty[index].text)
                print(empty[key].text)
                print(conditional[index].text)
                print(conditional[key].text)
                print(bare[index].text)
                print(bare[key].text)
                print(partial[index].text)
                print(partial[key].text)
                print(raw[index].text)
                print(raw[key].text)
            end
            "#,
        );
        assert_nil_checks(&ws, file_id, 10);
    }

    #[test]
    fn test_dynamic_index_keeps_forwarded_missing_returns() {
        for body in [
            "",
            "if flag then return { text = 'hello' } end",
            "local function error() end; error()",
            "error = function() end; error()",
        ] {
            let mut ws = VirtualWorkspace::new_with_init_std_lib();
            let source = format!(
                r#"
                ---@param flag boolean
                local function maybe(flag) {body} end
                local forward = maybe
                local options = setmetatable({{}}, {{
                    __index = function(_, key) return forward(key == 1) end,
                }})
                ---@param index integer
                ---@param key string
                local function read(index, key)
                    print(options[index].text)
                    print(options[key].text)
                end
                "#,
            );
            let file_id = ws.def(&source);
            assert_nil_checks(&ws, file_id, 2);
        }
    }

    #[test]
    fn test_dynamic_index_keeps_generic_callback_nil() {
        for (annotation, body, nil_checks) in [
            ("", "if flag then return { text = 'hello' } end", 2),
            (
                "---@return {text: string}?",
                "if flag then return { text = 'hello' } end",
                2,
            ),
            ("", "return { text = 'hello' }", 0),
        ] {
            let mut ws = VirtualWorkspace::new_with_init_std_lib();
            let source = format!(
                r#"
                ---@generic T
                ---@param f fun(flag: boolean): T
                ---@param flag boolean
                ---@return T
                local function call(f, flag) return f(flag) end
                ---@param flag boolean
                {annotation}
                local function value(flag) {body} end
                local options = setmetatable({{}}, {{
                    __index = function(_, key) return call(value, key == 1) end,
                }})
                ---@param index integer
                ---@param key string
                local function read(index, key)
                    print(options[index].text)
                    print(options[key].text)
                end
                "#,
            );
            let file_id = ws.def(&source);
            assert_nil_checks(&ws, file_id, nil_checks);
        }
    }

    #[test]
    fn test_dynamic_index_keeps_overloaded_generic_callback_nil() {
        // Fork: upstream forwards through the generic `call(maybe, …)` only (2 hits): the
        // shell leaves `lookup`'s return an unresolved `T`, which `table_missing_index_type`
        // reads as maybe missing. The fork reads an unbound callee generic as `unknown`
        // (a1e170a1, 6fda5bcd), so that read has no nil: a known gap, pinned so a change to it
        // shows. The direct forward keeps upstream's point: the `---@overload ...: nil` does
        // not hide the nil the main signature may return.
        for (forward, nil_checks) in [("call(maybe, key == 1)", 0), ("maybe(key == 1)", 2)] {
            let mut ws = VirtualWorkspace::new_with_init_std_lib();
            let file_id = ws.def(&format!(
                r#"
                ---@generic T
                ---@param f fun(flag: boolean): T
                ---@param flag boolean
                ---@return T
                local function call(f, flag) return f(flag) end
                ---@param flag boolean
                local function maybe(flag)
                    if flag then return {{ text = 'hello' }} end
                end
                ---@overload fun(self: table, key: string): nil
                local function lookup(_, key) return {forward} end
                local options = setmetatable({{}}, {{ __index = lookup }})
                ---@param index integer
                ---@param key string
                local function read(index, key)
                    print(options[index].text)
                    print(options[key].text)
                end
                "#,
            ));
            assert_nil_checks(&ws, file_id, nil_checks);
        }
    }

    #[test]
    fn test_dynamic_index_keeps_nil_after_later_error_replacement() {
        let mut ws = VirtualWorkspace::new_with_init_std_lib();
        assert!(!ws.has_no_diagnostic(
            DiagnosticCode::NeedCheckNil,
            r#"
            local function maybe(flag)
                if flag then return { text = 'hello' } end
                error('missing')
            end
            error = function() end
            local options = setmetatable({}, {
                __index = function(_, key) return maybe(key == 1) end,
            })
            ---@param index integer
            local function read(index) print(options[index].text) end
            "#,
        ));
    }

    #[test]
    fn test_dynamic_index_keeps_nil_after_large_integer_comparison() {
        let mut ws = VirtualWorkspace::new_with_init_std_lib();
        assert!(!ws.has_no_diagnostic(
            DiagnosticCode::NeedCheckNil,
            r#"
            local options = setmetatable({}, {
                __index = function()
                    if 9007199254740992 == 9007199254740993 then
                        return { text = 'hello' }
                    end
                end,
            })
            ---@param index integer
            local function read(index) print(options[index].text) end
            "#,
        ));
    }

    const CORRELATED_PICK: &str = r#"
            ---@param left boolean
            ---@param right boolean
            ---@return boolean, boolean, string?
            ---@return_overload true, true, string
            ---@return_overload true, false, nil
            ---@return_overload false, true, nil
            local function pick(left, right)
                if left and right then return true, true, 'hello' end
                if left then return true, false, nil end
                return false, true, nil
            end
    "#;

    #[test]
    fn test_correlated_guards_keep_nil_after_discriminant_write() {
        let mut ws = VirtualWorkspace::new_with_init_std_lib();
        assert!(!ws.has_no_diagnostic(
            DiagnosticCode::NeedCheckNil,
            &format!(
                r#"
            {CORRELATED_PICK}
            ---@param left boolean
            ---@param right boolean
            ---@param replace boolean
            local function read(left, right, replace)
                local a, b, value = pick(left, right)
                if replace then b = true end
                if a then
                    if b then print(value:upper()) end
                end
            end
            "#,
            ),
        ));
    }

    #[test]
    fn test_correlated_guards_keep_nil_after_captured_write() {
        for (body, call, nil_checks) in [
            ("b = true", "change()", 1),
            ("value = nil", "change()", 1),
            ("print(a)", "change()", 0),
            ("b = b", "change()", 0),
            ("b = true", "", 0),
            ("value = nil", "", 0),
        ] {
            let mut ws = VirtualWorkspace::new_with_init_std_lib();
            let file_id = ws.def(&format!(
                r#"
                {CORRELATED_PICK}
                ---@param left boolean
                ---@param right boolean
                local function read(left, right)
                    local a, b, value = pick(left, right)
                    local function change() {body} end
                    if a then
                        {call}
                        if b then print(value:upper()) end
                    end
                end
                "#,
            ));
            assert_nil_checks(&ws, file_id, nil_checks);
        }
    }

    #[test]
    fn test_correlated_guards_use_the_same_return_row() {
        let mut ws = VirtualWorkspace::new_with_init_std_lib();
        ws.def(&format!(
            r#"
            {CORRELATED_PICK}
            ---@param left boolean
            ---@param right boolean
            local function read(left, right)
                local a, b, value = pick(left, right)
                if a then
                    if b then successful = value end
                    if not b then missing = value end
                end
            end
        "#,
        ));
        assert_eq!(ws.expr_ty("successful"), ws.ty("string"));
        assert_eq!(ws.expr_ty("missing"), ws.ty("nil"));
    }

    #[test]
    fn test_correlated_guards_keep_nil_after_write() {
        let mut ws = VirtualWorkspace::new_with_init_std_lib();
        let file_id = ws.def(
            r#"
            ---@param flag boolean
            ---@return boolean, string?
            ---@return_overload true, string
            ---@return_overload false, nil
            local function pick(flag)
                if flag then return true, 'hello' end
                return false, nil
            end
            ---@param flag boolean
            ---@param replace boolean
            local function read(flag, replace)
                local ok, value = pick(flag)
                if ok then
                    success = value
                    print(value:upper())
                end
                if not ok then
                    failure = value
                    print(value:upper())
                end
                if replace then value = nil end
                if ok then
                    after_write = value
                    print(value:upper())
                end
            end
            "#,
        );
        assert_eq!(ws.expr_ty("success"), ws.ty("string"));
        assert_eq!(ws.expr_ty("failure"), ws.ty("nil"));
        assert_eq!(ws.expr_ty("after_write"), ws.ty("string?"));
        assert_nil_checks(&ws, file_id, 2);
    }

    #[test]
    fn test_guard_after_branch_assignment() {
        let mut ws = VirtualWorkspace::new_with_init_std_lib();
        let file_id = ws.def(
            r#"
            ---@param value string?
            ---@param flag boolean
            local function read(value, flag)
                if flag then value = 'hello' end
                print(value and value:upper())
            end

            ---@param hash (integer|fun(): integer)?
            local function normalize(hash)
                if type(hash) == 'number' then
                    local number = hash
                    hash = function() return number end
                end
                print(hash and hash())
            end
            "#,
        );
        assert_nil_checks(&ws, file_id, 0);
    }

    #[test]
    fn test_type_guards_follow_the_builtin_function() {
        let mut ws = VirtualWorkspace::new_with_init_std_lib();
        let file_id = ws.def(
            r#"
            ---@param aliased string?
            ---@param reassigned string?
            local function check_alias(aliased, reassigned)
                local classify = type
                if classify(aliased) == 'string' then aliased:upper() end

                local kind = classify(aliased)
                if kind == 'string' then aliased:upper() end

                local is_string = classify(aliased) == 'string'
                if is_string then aliased:upper() end

                classify = function(_) return 'string' end
                if classify(reassigned) == 'string' then reassigned:upper() end
            end

            local function type(_) return 'string' end

            ---@param shadowed string?
            local function check_shadowing(shadowed)
                if type(shadowed) == 'string' then shadowed:upper() end

                local kind = type(shadowed)
                if kind == 'string' then shadowed:upper() end

                local is_other = type(shadowed) ~= 'string'
                if is_other then return end
                shadowed:upper()
            end
            "#,
        );

        assert_nil_checks_at(
            &ws,
            file_id,
            &["reassigned", "shadowed", "shadowed", "shadowed"],
        );
    }

    #[test]
    fn test_saved_type_guards_keep_nil_after_writes() {
        let mut ws = VirtualWorkspace::new_with_init_std_lib();
        let file_id = ws.def(
            r#"
            ---@param by_kind string?
            ---@param by_flag string?
            ---@param changed string?
            ---@param unchanged string?
            ---@param replacement string?
            local function read(by_kind, by_flag, changed, unchanged, replacement)
                local classify = type
                local kind = classify(by_kind)
                kind = 'string'
                if kind == 'string' then by_kind:upper() end

                local flag = classify(by_flag) == 'string'
                flag = true
                if flag then by_flag:upper() end

                local function replace() changed = replacement end
                local was_string = classify(changed) == 'string'
                replace()
                if was_string then changed:upper() end

                unchanged = replacement
                local saved_kind = classify(unchanged)
                classify = function(_) return 'number' end
                if saved_kind == 'string' then unchanged:upper() end
                unchanged = replacement
            end
            "#,
        );

        assert_nil_checks_at(&ws, file_id, &["by_kind", "by_flag", "changed"]);
    }

    #[test]
    fn test_saved_type_guard_keeps_correlated_nil_after_write() {
        let mut ws = VirtualWorkspace::new_with_init_std_lib();
        let file_id = ws.def(
            r#"
            ---@param flag boolean
            ---@return string | integer, string?
            ---@return_overload string, string
            ---@return_overload integer, nil
            local function pick(flag)
                if flag then return 'tag', 'text' end
                return 1, nil
            end

            ---@param flag boolean
            local function read(flag)
                local classify = type
                local tag, result = pick(flag)
                local kind = classify(tag)
                kind = 'string'
                if kind == 'string' then result:upper() end
            end
            "#,
        );

        assert_nil_checks_at(&ws, file_id, &["result"]);
    }

    #[test]
    fn test_saved_type_guard_keeps_all_table_return_rows() {
        let mut ws = VirtualWorkspace::new_with_init_std_lib();
        ws.def(
            r#"
            ---@class GuardRecord
            ---@field name string

            ---@param table_row boolean
            ---@param record_row boolean
            ---@return table | GuardRecord | string, string?
            ---@return_overload table, string
            ---@return_overload GuardRecord, nil
            ---@return_overload string, string
            local function pick(table_row, record_row)
                if table_row then return {}, 'text' end
                if record_row then
                    ---@type GuardRecord
                    local tag = { name = 'name' }
                    return tag, nil
                end
                return 'tag', 'text'
            end

            ---@param table_row boolean
            ---@param record_row boolean
            local function read(table_row, record_row)
                local classify = type
                local tag, result = pick(table_row, record_row)
                local kind = classify(tag)
                if kind == 'table' then
                    table_result = result
                else
                    string_result = result
                end
            end
            "#,
        );

        assert_eq!(ws.expr_ty("table_result"), ws.ty("string?"));
        assert_eq!(ws.expr_ty("string_result"), ws.ty("string"));
    }

    #[test]
    fn test_saved_type_guard_tracks_loop_writes() {
        let mut ws = VirtualWorkspace::new_with_init_std_lib();
        let file_id = ws.def(
            r#"
            ---@param refreshed string?
            ---@param stale string?
            ---@param after_loop string?
            ---@param run boolean
            local function read(refreshed, stale, after_loop, run)
                local classify = type
                local stale_kind = classify(stale)
                local before_loop = classify(after_loop)

                while run do
                    local fresh_kind = classify(refreshed)
                    if fresh_kind == 'string' then refreshed:upper() end
                    if stale_kind == 'string' then stale:upper() end
                    refreshed = nil
                    stale = nil
                    after_loop = nil
                end

                if before_loop == 'string' then after_loop:upper() end
            end
            "#,
        );

        assert_nil_checks_at(&ws, file_id, &["stale", "after_loop"]);
    }

    #[test]
    fn test_saved_type_guard_follows_loop_exits() {
        for header in [
            "while run do",
            "for _ = 1, count do",
            "for _ in pairs(entries) do",
        ] {
            let mut ws = VirtualWorkspace::new_with_init_std_lib();
            let file_id = ws.def(&format!(
                r#"
                ---@param on_other_branch string?
                ---@param on_return string?
                ---@param on_break string?
                ---@param stop boolean
                ---@param run boolean
                ---@param count integer
                ---@param entries table
                local function read(on_other_branch, on_return, on_break, stop, run, count, entries)
                    local classify = type
                    local branch_kind = classify(on_other_branch)
                    if stop then
                        {header}
                            on_other_branch = nil
                            break
                        end
                        return
                    end
                    if branch_kind == 'string' then on_other_branch:upper() end

                    local return_kind = classify(on_return)
                    {header}
                        on_return = nil
                        return
                    end
                    if return_kind == 'string' then on_return:upper() end

                    local break_kind = classify(on_break)
                    {header}
                        on_break = nil
                        break
                    end
                    if break_kind == 'string' then on_break:upper() end
                end
                "#,
            ));

            assert_nil_checks_at(&ws, file_id, &["on_break"]);
        }
    }

    #[test]
    fn test_saved_type_guard_follows_loop_back_edges() {
        for (header, footer) in [
            ("for _ in pairs(entries) do", "end"),
            ("repeat", "until done"),
        ] {
            let mut ws = VirtualWorkspace::new_with_init_std_lib();
            let file_id = ws.def(&format!(
                r#"
                ---@param stale string?
                ---@param refreshed string?
                ---@param entries table
                ---@param done boolean
                local function read(stale, refreshed, entries, done)
                    local kind = type(stale)
                    {header}
                        if kind == 'string' then stale:upper() end
                        stale = nil
                    {footer}

                    {header}
                        local fresh_kind = type(refreshed)
                        if fresh_kind == 'string' then refreshed:upper() end
                        refreshed = nil
                    {footer}
                end
                "#,
            ));

            assert_nil_checks_at(&ws, file_id, &["stale"]);
        }
    }

    #[test]
    fn test_saved_type_guard_follows_goto_paths() {
        let mut ws = VirtualWorkspace::new_with_init_std_lib();
        let file_id = ws.def(
            r#"
            ---@param forward string?
            ---@param indirect string?
            ---@param skipped string?
            ---@param run boolean
            local function read(forward, indirect, skipped, run)
                local forward_kind = type(forward)
                while run do
                    goto write
                    ::write::
                    forward = nil
                    break
                end
                if forward_kind == 'string' then forward:upper() end

                local indirect_kind = type(indirect)
                while run do
                    goto start
                    ::write::
                    indirect = nil
                    goto leave
                    ::start::
                    goto write
                    ::leave::
                    break
                end
                if indirect_kind == 'string' then indirect:upper() end

                local skipped_kind = type(skipped)
                while run do
                    goto leave
                    ::unused::
                    skipped = nil
                    ::leave::
                    break
                end
                if skipped_kind == 'string' then skipped:upper() end
            end
            "#,
        );

        assert_nil_checks_at(&ws, file_id, &["forward", "indirect"]);
    }

    #[test]
    fn test_saved_type_guard_ignores_writes_in_unused_local_function() {
        let mut ws = VirtualWorkspace::new_with_init_std_lib();
        let file_id = ws.def(
            r#"
            ---@param value string?
            local function read(value)
                local kind = type(value)
                local function unused() value = nil end
                if kind == 'string' then value:upper() end
            end
            "#,
        );

        assert_nil_checks_at(&ws, file_id, &[]);
    }

    #[test]
    fn test_saved_nil_check_narrows_global() {
        let mut ws = VirtualWorkspace::new_with_init_std_lib();
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::NeedCheckNil,
            r#"
            ---@type string?
            value = nil

            local function read()
                local present = value ~= nil
                if present then value:upper() end
            end
            "#,
        ));
    }

    #[test]
    fn test_saved_type_guard_tracks_global_writes() {
        let mut ws = VirtualWorkspace::new_with_init_std_lib();
        let file_id = ws.def(
            r#"
            ---@param optional string?
            ---@param run boolean
            local function read(optional, run)
                unchanged = optional
                local unchanged_kind = type(unchanged)
                if unchanged_kind == 'string' then unchanged:upper() end

                replaced = optional
                local old_kind = type(replaced)
                replaced = nil
                if old_kind == 'string' then replaced:upper() end

                through_environment = optional
                local classify = type
                local environment_kind = classify(through_environment)
                _G.through_environment = nil
                if environment_kind == 'string' then through_environment:upper() end

                loop_value = optional
                local before_loop = classify(loop_value)
                while run do loop_value = nil; break end
                if before_loop == 'string' then loop_value:upper() end
            end
            "#,
        );

        assert_nil_checks_at(
            &ws,
            file_id,
            &["replaced", "through_environment", "loop_value"],
        );
    }

    #[test]
    fn test_type_guard_comparison_operators() {
        for (operator, when_true, when_false) in [
            ("==", "string", "nil"),
            ("~=", "nil", "string"),
            ("<", "string?", "string?"),
            ("<=", "string?", "string?"),
            (">", "string?", "string?"),
            (">=", "string?", "string?"),
        ] {
            for (setup, left, right) in [
                ("", "type(value)", "'string'"),
                ("local classify = type", "('string')", "(classify(value))"),
                ("local kind = type(value)", "kind", "'string'"),
            ] {
                let mut ws = VirtualWorkspace::new_with_init_std_lib();
                ws.def(&format!(
                    r#"
                    ---@param value string?
                    local function compare(value)
                        {setup}
                        if {left} {operator} {right} then
                            on_true = value
                        else
                            on_false = value
                        end
                    end
                    "#,
                ));

                assert_eq!(
                    (ws.expr_ty("on_true"), ws.expr_ty("on_false")),
                    (ws.ty(when_true), ws.ty(when_false)),
                    "{left} {operator} {right}",
                );
            }
        }
    }

    #[test]
    fn test_guards_do_not_hide_nil_after_merge_or_write() {
        let mut ws = VirtualWorkspace::new_with_init_std_lib();
        let file_id = ws.def(
            r#"
            ---@param value string?
            ---@param flag boolean
            local function read(value, flag)
                if flag then value = 'hello' end
                print(value and value:upper())
                print(value:upper())
                if value then
                    value = nil
                    print(value:upper())
                end
            end
            "#,
        );
        assert_nil_checks(&ws, file_id, 2);
    }

    fn check_class_array_guard(element_type: &str, body: &str, expected_codes: &[DiagnosticCode]) {
        let mut ws = VirtualWorkspace::new_with_init_std_lib();
        let mut emmyrc = ws.get_emmyrc();
        emmyrc.strict.array_index = true;
        ws.update_emmyrc(emmyrc);
        let file_id = ws.def(&format!(
            r#"
            ---@class Container
            ---@field items {element_type}[]
            local _Container = {{}}

            ---@param t Container
            ---@param _other Container
            ---@param _index integer
            local function read(t, _other, _index)
                {body}
            end
            read({{ items = {{ 'hello' }} }}, {{ items = {{}} }}, 1)
            "#,
        ));
        let diagnostics = ws
            .analysis
            .diagnose_file(file_id, CancellationToken::new())
            .expect("diagnostics");
        let expected = expected_codes
            .iter()
            .map(|code| Some(NumberOrString::String(code.get_name().to_string())))
            .collect::<Vec<_>>();
        assert_eq!(
            diagnostics
                .iter()
                .map(|d| d.code.clone())
                .collect::<Vec<_>>(),
            expected,
            "{body}: {diagnostics:#?}"
        );
    }

    #[test]
    fn test_class_array_element_guards() {
        for body in [
            "if t.items[1] then print(t.items[1]:sub(1)) end",
            "if not t.items[1] then return end; print(t.items[1]:sub(1))",
            "if t.items[1] ~= nil then print(t.items[1]:sub(1)) end",
            "if t.items[1] == nil then return end; print(t.items[1]:sub(1))",
            "if t.items[1] then t.items[2] = 'other'; print(t.items[1]:sub(1)) end",
            "t.items = {}; if t.items[1] then print(t.items[1]:sub(1)) end",
            "if t.items[1] then t.items[1] = t.items[1]:sub(1) end",
            "t.items[1] = t.items[2]; if t.items[1] then print(t.items[1]:sub(1)) end",
        ] {
            check_class_array_guard("string", body, &[]);
        }
    }

    #[test]
    fn test_class_array_element_guard_writes() {
        for body in [
            "if t.items[1] then t.items[1] = nil; print(t.items[1]:sub(1)) end",
            "if t.items[1] then t.items[1.0] = nil; print(t.items[1]:sub(1)) end",
            "if t.items[1] then t.items[1e0] = nil; print(t.items[1]:sub(1)) end",
            "if t.items[1] then t.items = {}; print(t.items[1]:sub(1)) end",
            "if t.items[1] then t = _other; print(t.items[1]:sub(1)) end",
            "if t.items[1] then t.items[_index] = nil; print(t.items[1]:sub(1)) end",
            "if t.items[1] then if _index == 1 then t.items = {} end; print(t.items[1]:sub(1)) end",
        ] {
            check_class_array_guard(
                "string",
                body,
                &[
                    DiagnosticCode::ParamTypeMismatch,
                    DiagnosticCode::NeedCheckNil,
                ],
            );
        }
    }

    #[test]
    fn test_class_array_element_guard_scope() {
        for body in [
            "print(t.items[1]:sub(1))",
            "if t.items[1] then print(t.items[2]:sub(1)) end",
            "if t.items[1] then end; print(t.items[1]:sub(1))",
            "if t.items[1] then print(_other.items[1]:sub(1)) end",
            "if t.items[1] then local function later() print(t.items[1]:sub(1)) end; t.items = {}; later() end",
            "if (t.items[1] ~= nil) ~= nil then print(t.items[1]:sub(1)) end",
            "if (not not t.items[1]) ~= nil then print(t.items[1]:sub(1)) end",
        ] {
            check_class_array_guard(
                "string",
                body,
                &[
                    DiagnosticCode::ParamTypeMismatch,
                    DiagnosticCode::NeedCheckNil,
                ],
            );
        }
        check_class_array_guard(
            "string",
            "if t.items[1] then local t = _other; print(t.items[1]:sub(1)) end",
            &[
                DiagnosticCode::RedefinedLocal,
                DiagnosticCode::ParamTypeMismatch,
                DiagnosticCode::NeedCheckNil,
            ],
        );
    }

    #[test]
    fn test_class_array_element_guard_preserves_assignment_type() {
        for (value, expected) in [
            ("'hello'", &[] as &[DiagnosticCode]),
            ("1", &[DiagnosticCode::AssignTypeMismatch]),
        ] {
            check_class_array_guard(
                "(string|number)",
                &format!(
                    r#"
                    t.items[1] = {value}
                    if t.items[1] then
                        ---@type string
                        local _s = t.items[1]
                    end
                    "#,
                ),
                expected,
            );
        }
    }

    #[test]
    fn test_issue_245() {
        let mut ws = VirtualWorkspace::new();

        assert!(ws.has_no_diagnostic(
            DiagnosticCode::NeedCheckNil,
            r#"
        local a --- @type table?
        local _ = (a and a.type == 'change') and a.field
        "#
        ));
    }
    #[test]
    fn test_issue_402() {
        let mut ws = VirtualWorkspace::new();
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::NeedCheckNil,
            r#"
            ---@class A
            local a = {}

            ---@param self table?
            function a.new(self)
                if self then
                    self.a = 1
                end
            end
        "#
        ));
    }

    #[test]
    fn test_issue_474() {
        let mut ws = VirtualWorkspace::new_with_init_std_lib();
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::NeedCheckNil,
            r#"
            ---@class Range4
            ---@class TSNode: userdata
            ---@field range fun(self: TSNode): Range4

            ---@param node_or_range TSNode|Range4
            ---@return Range4
            function foo(node_or_range)
                if type(node_or_range) == 'table' then
                    return node_or_range
                else
                    return node_or_range:range()
                end
            end
            "#
        ));
    }

    #[test]
    fn test_cast() {
        let mut ws = VirtualWorkspace::new();
        ws.def(
            r#"
            ---@class Cast1
            ---@field get fun(self: self, a: number): Cast1?
            ---@field get2 fun(self: self, a: number): Cast1?
        "#,
        );
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::NeedCheckNil,
            r#"
                ---@type Cast1
                local A

                local a = A:get(1) --[[@cast -?]]
                    :get2(2)
            "#
        ));
    }

    #[test]
    fn test_issue_895_891() {
        let mut ws = VirtualWorkspace::new();
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::NeedCheckNil,
            r#"
        local t = {
        123,
        234,
        345,
        }

        ---@param id number
        function test(id) end

        for i = 1, #t do
            test(t[i]) -- expected 'number' but found (123|234|345)?
        end
        "#,
        ));
    }

    #[test]
    fn test_issue_886() {
        let mut ws = VirtualWorkspace::new();
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::AssignTypeMismatch,
            r#"
        ---@type string[]
        local a = {}

        -- if #a == 0 then return end
        if not a[1] then return end

        -- ---@type string
        -- local s = a[1]

        ---@type string
        local s = a[#a]
        "#,
        ));
    }

    #[test]
    fn test_asserted_index_assignment_prefix_is_not_nil() {
        let mut ws = VirtualWorkspace::new();
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::NeedCheckNil,
            r#"
        ---@type integer[][]
        local res
        res[1][1] = assert(res[1])[2]
        "#,
        ));
    }

    #[test]
    fn test_numeric_for_len_expr_narrows_loop_body_value_to_non_nil() {
        let mut ws = VirtualWorkspace::new();
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::NeedCheckNil,
            r#"
        ---@type false|fun(...)[]?
        local calls

        -- `#calls` itself may raise; the body read is what this pins.
        ---@diagnostic disable-next-line: need-check-nil
        for i = 1, #calls do
            calls[i](...)
        end
        "#,
        ));
    }

    // `not` 守卫的 else 分支同样应去掉 nil, 不再要求判空.
    #[test]
    fn test_not_member_else_branch_narrows() {
        let mut ws = VirtualWorkspace::new();
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::NeedCheckNil,
            r#"
        ---@class Fix01
        ---@field _main Fix01.T?
        local M = {}

        ---@class Fix01.T
        ---@field get fun(): boolean

        function M:bind()
            if not self._main then
                return true
            else
                local child = self._main:get()
                return child
            end
        end
        return M
        "#,
        ));
    }

    // `not` 的真分支把成员收窄为 nil, 其中的成员访问仍应判空.
    #[test]
    fn test_not_member_true_branch_narrows_to_nil() {
        let mut ws = VirtualWorkspace::new();
        let file = ws.def(
            r#"
        ---@class Fix01
        ---@field _main Fix01.T?
        local M = {}

        ---@class Fix01.T
        ---@field get fun(): boolean

        function M:bind()
            if not self._main then
                local child = self._main:get()
                return child
            end
        end
        return M
        "#,
        );
        let model = ws.analysis.semantic_model(file);
        let chunk = model.chunk().expect("chunk");
        let access = chunk
            .descendants::<LuaIndexExpr>()
            .filter(|index| index.syntax().text() == "self._main")
            .last()
            .expect("member access");
        assert_eq!(
            model.type_of_expr_at(access.get_syntax_id(), access.get_position()),
            LuaType::Nil
        );
    }

    // 运行时成员写入之后, `and` / `if` 守卫仍应把同一访问路径收窄为非空.
    #[test]
    fn test_runtime_member_write_then_guard_narrows() {
        for body in [
            "local aid = runtime.client and runtime.client.aid",
            "if runtime.client then local aid = runtime.client.aid end",
        ] {
            let mut ws = VirtualWorkspace::new();
            let source = format!(
                r#"
        ---@class Fix01.Client
        ---@field aid integer
        ---@class Fix01.Runtime
        ---@field client? Fix01.Client
        ---@type Fix01.Runtime
        local runtime = {{}}
        local M = {{}}
        runtime.client = runtime.client or nil
        function M.next_request_id()
            {body}
        end
        return M
        "#
            );
            assert!(
                ws.has_no_diagnostic(DiagnosticCode::NeedCheckNil, &source),
                "{body}"
            );
        }
    }

    #[test]
    fn test_not_member_early_return_guard() {
        let mut ws = VirtualWorkspace::new();
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::NeedCheckNil,
            r#"
        ---@class Fix01
        ---@field _main Fix01.T?
        local M = {}

        ---@class Fix01.T
        ---@field get fun(): boolean

        function M:bind()
            if not self._main then
                return
            end
            local child = self._main:get()
            return child
        end
        return M
        "#,
        ));
    }

    #[test]
    fn test_different_asserted_index_assignment_prefix_still_needs_nil_check() {
        let mut ws = VirtualWorkspace::new();
        assert!(!ws.has_no_diagnostic(
            DiagnosticCode::NeedCheckNil,
            r#"
        ---@type integer[][]
        local res
        res[1][1] = assert(res[2])[2]
        "#,
        ));
    }

    #[test]
    fn test_metatable_index_takes_declared_type_of_table() {
        let mut ws = VirtualWorkspace::new_with_init_std_lib();
        // `__index = G` where `---@type Api` declares `G = {}`: the proxy reads `Api`'s fields.
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::NeedCheckNil,
            r#"
            ---@class Dsp
            ---@field exec fun(s: string): integer

            ---@class Api
            ---@field dsp Dsp

            ---@type Api
            G = {}

            ---@type Api
            local L = {}

            local hl = setmetatable({ bind = 1 }, { __index = G })
            local n = hl.dsp.exec('x')
            local hl2 = setmetatable({}, { __index = L })
            local m = hl2.dsp.exec('y')
        "#
        ));
    }

    #[test]
    fn test_numeric_for_bound_by_field_path_length() {
        let mut ws = VirtualWorkspace::new_with_init_std_lib();
        // `for i = 1, #t.list` bounds `t.list[i]` as `for i = 1, #list` bounds `list[i]`.
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::NeedCheckNil,
            r#"
            ---@class Holder
            ---@field list string[]

            ---@type Holder
            local t = { list = {} }
            for i = 1, #t.list do
                print(t.list[i]:upper())
            end
        "#
        ));
        // A different path is not bounded by it.
        assert!(!ws.has_no_diagnostic(
            DiagnosticCode::NeedCheckNil,
            r#"
            ---@class Holder2
            ---@field list string[]
            ---@field other string[]

            ---@type Holder2
            local t = { list = {}, other = {} }
            for i = 1, #t.list do
                print(t.other[i]:upper())
            end
        "#
        ));
    }

    #[test]
    fn test_and_narrows_after_merge_of_earlier_guard() {
        // After `if prev and ok()` merges back to `St?`, the later `prev and prev.sig` still
        // narrows its right side, even when an unguarded read of `prev` memoized the merge
        // first. Needs the std library and every check: with less, nothing reads `prev`
        // before the guarded read, and the test passes without the fix.
        let mut ws = VirtualWorkspace::new_with_init_std_lib();
        let file_id = ws.def(
            r#"
            ---@class St
            ---@field sig string

            ---@return St?
            local function decode() end

            ---@return boolean
            local function ok() return true end

            local prev = decode()
            if prev and ok() then end
            print(prev and prev.sig)
        "#,
        );
        let diagnostics = ws
            .analysis
            .diagnose_file(file_id, CancellationToken::new())
            .unwrap_or_default();
        let code = Some(NumberOrString::String(
            DiagnosticCode::NeedCheckNil.get_name().to_string(),
        ));
        assert!(
            !diagnostics.iter().any(|diag| diag.code == code),
            "{diagnostics:#?}"
        );
    }

    /// A generic `T -?` return drops `nil` also when the function is a member of a
    /// `---@class` table defined in another file.
    #[test]
    fn test_required_class_module_not_null_return() {
        let mut ws = VirtualWorkspace::new();
        ws.def_file(
            "chk.lua",
            r#"
            ---@class Chk
            local chk = {}
            ---@generic T
            ---@param act T
            ---@return T -?
            function chk.truthy(act) return act end
            return chk
            "#,
        );
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::NeedCheckNil,
            r#"
            local chk = require 'chk'
            ---@type string?
            local q
            print(chk.truthy(q):len())
            "#,
        ));
    }

    /// An `--[[@as T]]` inside parentheses casts the parenthesized value: `(ctx --[[@as Sub]]).f`
    /// reads `Sub`'s field, not the declared type's (where a missing field reads nil).
    #[test]
    fn test_paren_inner_cast_types_index_prefix() {
        let mut ws = VirtualWorkspace::new();
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::NeedCheckNil,
            r#"
            ---@class Api
            ---@field dispatch fun(d: any)

            ---@class Base
            ---@field log any

            ---@class Sub : Base
            ---@field hl Api

            ---@param ctx Base
            local function f(ctx)
                local hl = (ctx --[[@as Sub]]).hl
                hl.dispatch(1)
            end
            "#,
        ));
    }

    /// `return M` where `local M = f() --[[@as T]]`: the module exports `T` also when no
    /// `---@class` is attached to `M` (here a blank line detaches it) and `f()` is opaque.
    #[test]
    fn test_required_module_export_keeps_as_cast() {
        let mut ws = VirtualWorkspace::new();
        ws.def_file(
            "mylog.lua",
            r#"
            ---@class Base
            local Base = {}
            function Base:i() end

            ---@class MyLog : Base

            local log = Base.new() --[[@as MyLog]]
            return log
            "#,
        );
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::NeedCheckNil,
            r#"
            local log = require 'mylog'
            log:i()
            "#,
        ));
    }

    /// An optional function field may be nil: an unguarded call is flagged.
    #[test]
    fn test_optional_function_field_call_needs_check() {
        let mut ws = VirtualWorkspace::new();
        assert!(!ws.has_no_diagnostic(
            DiagnosticCode::NeedCheckNil,
            r#"
            ---@class OptFunCall
            ---@field f? fun()

            ---@param t OptFunCall
            local function a(t)
                t.f()
            end
            "#
        ));
        // A guard still narrows it.
        for body in [
            "if not t.f then return end\nt.f()",
            "if _flag or not t.f then return end\nt.f()",
            "if t.f then t.f() end",
        ] {
            assert!(
                ws.has_no_diagnostic(
                    DiagnosticCode::NeedCheckNil,
                    &format!(
                        "---@param t OptFunCall\n---@param _flag boolean\nlocal function a(t, _flag)\n{body}\nend"
                    ),
                ),
                "{body}"
            );
        }
    }

    #[test]
    fn test_numeric_for_bound_through_a_local_alias_of_the_path() {
        let mut ws = VirtualWorkspace::new_with_init_std_lib();
        // `#list` bounds `t.list[i]` when `list` is a local alias of `t.list`, as member
        // narrowing reads such aliases.
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::NeedCheckNil,
            r#"
            ---@class Holder
            ---@field list string[]

            ---@type Holder
            local t = { list = {} }
            local list = t.list
            for i = 1, #list do
                print(t.list[i]:upper())
            end
        "#
        ));
        // A path written inside the loop is no longer the alias's.
        assert!(!ws.has_no_diagnostic(
            DiagnosticCode::NeedCheckNil,
            r#"
            ---@class Holder3
            ---@field list string[]

            ---@type Holder3
            local t = { list = {} }
            local list = t.list
            for i = 1, #list do
                t.list = {}
                print(t.list[i]:upper())
            end
        "#
        ));
    }
    #[test]
    fn test_guard_narrows_field_written_in_another_function() {
        // `init` writes the field, so the read takes the runtime member's type; the `and`
        // guard must still narrow it, through `Store.x` and through a method's `self.x`.
        let mut ws = VirtualWorkspace::new();
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::NeedCheckNil,
            r#"
            ---@class Checks
            ---@field safe boolean?

            ---@class Store
            ---@field checks Checks?
            local Store = {}

            ---@param checks Checks?
            function Store.init(checks) Store.checks = checks end

            function Store.use()
                if Store.checks and Store.checks.safe then return 1 end
            end
        "#
        ));
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::NeedCheckNil,
            r#"
            ---@class Checks2
            ---@field safe boolean?

            ---@class Store2
            ---@field checks Checks2?
            local Store2 = {}

            ---@param checks Checks2?
            function Store2:init(checks) self.checks = checks end

            function Store2:use()
                if self.checks and self.checks.safe then return 1 end
            end
        "#
        ));
    }

    #[test]
    fn test_strict_array_index_of_any_or_unknown_elements_is_not_nullable() {
        // `any` and `unknown` already admit nil, so a strict array index adds nothing to them: a
        // call through `{ ... }` of unannotated varargs is not "may be nil".
        let mut ws = VirtualWorkspace::new();
        let mut emmyrc = ws.get_emmyrc();
        emmyrc.strict.array_index = true;
        ws.update_emmyrc(emmyrc);
        for body in [
            "---@type any[]\nlocal a = {}\na[n]()\nprint(a[n].x)",
            "---@type unknown[]\nlocal u = {}\nu[n]()\nprint(u[n].x)",
            "local ps = { ... }\nlocal last = ps[n]\nlast()\nps[n]()",
            "local ps = { ... }\nps[1]()",
        ] {
            assert!(
                ws.has_no_diagnostic(
                    DiagnosticCode::NeedCheckNil,
                    &format!("local function f(n, ...)\n---@cast n integer\n{body}\nend"),
                ),
                "{body}"
            );
        }
        assert!(!ws.has_no_diagnostic(
            DiagnosticCode::NeedCheckNil,
            r#"
            ---@param n integer
            local function f(n)
                ---@type string[]
                local s = {}
                print(s[n]:upper())
            end
        "#
        ));
    }

    #[test]
    fn test_call_through_an_undefined_field_is_left_to_undefined_field() {
        // An undefined member reads as `nil`; undefined-field already names that site, and a
        // second "may be nil" for it would survive the undefined-field suppression meant for it.
        let mut ws = VirtualWorkspace::new();
        let source = r#"
            ---@class Obj
            ---@field cls table

            ---@class Cls
            ---@field new fun(self: Cls): Obj

            ---@param C Cls
            local function f(C)
                local p = C:new()
                p:sum()
                print(p.sum.x)
                ---@diagnostic disable-next-line: undefined-field
                p.other()
            end
        "#;
        assert!(ws.has_no_diagnostic(DiagnosticCode::NeedCheckNil, source));
        assert!(!ws.has_no_diagnostic(DiagnosticCode::UndefinedField, source));
        // A declared optional member still needs its check.
        assert!(!ws.has_no_diagnostic(
            DiagnosticCode::NeedCheckNil,
            r#"
            ---@class Obj2
            ---@field sum (fun(self: Obj2): integer)?

            ---@param p Obj2
            local function f(p)
                p:sum()
            end
        "#
        ));
    }

    #[test]
    fn test_gmatch_captures_after_the_first_are_strings() {
        // The loop ends when the first capture is nil; while it runs, every capture matched.
        let mut ws = VirtualWorkspace::new_with_init_std_lib();
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::NeedCheckNil,
            r#"
            local src = 'a=b'
            for k, v in src:gmatch '(%w+)=(%w+)' do
                print(k:upper(), v:upper())
            end
        "#
        ));
        // A single call outside a loop still yields a possibly-nil first capture.
        assert!(!ws.has_no_diagnostic(
            DiagnosticCode::NeedCheckNil,
            r#"
            local src = 'a=b'
            local k = src:gmatch '(%w+)'()
            print(k:upper())
        "#
        ));
    }

    #[test]
    fn test_dynamic_index_guard_by_local_key() {
        // A dynamic key named by a local identifies the access: the guard covers the same `toks[k]`.
        let mut ws = VirtualWorkspace::new();
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::NeedCheckNil,
            r#"
            ---@class Tok
            ---@field line integer

            ---@param toks Tok[]
            ---@param k integer
            local function f(toks, k)
                local line = toks[k] and toks[k].line
                while toks[k] and toks[k].line == line do
                    k = k + 1
                end
                if toks[k] ~= nil then return toks[k].line end
            end
            return f
        "#
        ));
    }

    #[test]
    fn test_dynamic_index_guard_lost_on_key_or_slot_write() {
        let mut ws = VirtualWorkspace::new();
        // The key moved: `toks[k]` is now another slot.
        assert!(!ws.has_no_diagnostic(
            DiagnosticCode::NeedCheckNil,
            r#"
            ---@class Tok
            ---@field line integer

            ---@param toks Tok[]
            ---@param k integer
            local function f(toks, k)
                if toks[k] then
                    k = k + 1
                    return toks[k].line
                end
            end
            return f
        "#
        ));
        // A different local key is a different access.
        assert!(!ws.has_no_diagnostic(
            DiagnosticCode::NeedCheckNil,
            r#"
            ---@class Tok
            ---@field line integer

            ---@param toks Tok[]
            ---@param k integer
            ---@param j integer
            local function f(toks, k, j)
                if toks[k] then return toks[j].line end
            end
            return f
        "#
        ));
        // A literal-key write may be the same slot.
        assert!(!ws.has_no_diagnostic(
            DiagnosticCode::NeedCheckNil,
            r#"
            ---@class Tok
            ---@field line integer

            ---@param toks Tok[]
            ---@param k integer
            local function f(toks, k)
                if toks[k] then
                    toks[1] = nil
                    return toks[k].line
                end
            end
            return f
        "#
        ));
    }

    #[test]
    fn test_dynamic_index_guard_by_length_key() {
        let mut ws = VirtualWorkspace::new();
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::NeedCheckNil,
            r#"
            ---@class Stage
            ---@field final boolean

            ---@param stages Stage[]
            local function f(stages)
                return stages[#stages] and stages[#stages].final
            end
            return f
        "#
        ));
        // Any write below the length's path may move it.
        assert!(!ws.has_no_diagnostic(
            DiagnosticCode::NeedCheckNil,
            r#"
            ---@class Stage
            ---@field final boolean

            ---@param stages Stage[]
            ---@param other Stage[]
            local function f(stages, other)
                if stages[#other] then
                    other[#other + 1] = stages[1]
                    return stages[#other].final
                end
            end
            return f
        "#
        ));
    }

    #[test]
    fn test_length_of_nullable_operand() {
        let mut ws = VirtualWorkspace::new();
        // `#nil` raises, as `nil.x` does.
        assert!(!ws.has_no_diagnostic(
            DiagnosticCode::NeedCheckNil,
            r#"
            ---@param w string?
            local function f(w) return #w end
            return f
        "#
        ));
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::NeedCheckNil,
            r#"
            ---@param w string?
            local function f(w) return w and #w end
            return f
        "#
        ));
        // Where it yields a value, the length is an integer, not the operand's `string?`.
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::ParamTypeMismatch,
            r#"
            ---@param n integer
            local function take(n) end
            ---@param w string?
            local function f(w) take(#w) take(1 + #w - 1) end
            return f
        "#
        ));
    }

    /// Arithmetic on nil raises, as `#nil` does. Each operand that may be nil is reported once.
    #[test]
    fn test_arithmetic_on_nullable_operand() {
        for (body, expected) in [
            ("return x - 1", 1),
            ("return 1 + x", 1),
            ("return x * x", 2),
            ("return x / 2, x // 2, x % 2, x ^ 2", 4),
            ("return -x", 1),
            // `#y` raises on nil, but a length is never nil: only `y` is reported.
            ("return #y + 1", 1),
            // A missing member is undefined-field's to report, its length too.
            ("return #b.missing + 1", 0),
            // An operand typed bare `nil` is an inference gap (a field of a `table` call result,
            // `select` over unknown values), not a value that may be nil: left alone.
            ("return tb().x + 1", 0),
            // Guarded, defaulted, or not nil at all.
            ("return x and x - 1", 0),
            ("if x then return x - 1 end", 0),
            ("return (x or 0) - 1", 0),
            ("return a + 1, -a", 0),
            ("local s = 0 for i = 1, #t do s = s + t[i] end return s", 0),
            // Neither concatenation nor bitwise operators are arithmetic here (0.25.1 did not check them).
            ("return x .. '', x & 1", 0),
        ] {
            let source = format!(
                r#"
                ---@class NcnBox
                local NcnBox = {{}}

                ---@alias NcnInfo table

                ---@return NcnInfo
                local function tb() return {{}} end

                ---@param x integer?
                ---@param a any
                ---@param t integer[]
                ---@param y any?
                ---@param b NcnBox
                local function f(x, a, t, y, b)
                    {body}
                end
                return f
                "#
            );
            assert_eq!(
                count_by_code(&check_source(&source), DiagnosticCode::NeedCheckNil),
                expected,
                "{body}"
            );
        }
    }

    #[test]
    fn test_guard_after_cast_narrows_the_cast_type() {
        let mut ws = VirtualWorkspace::new();
        // The guard follows the cast, so it narrows what the cast set (both read the decl's trace).
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::NeedCheckNil,
            r#"
            ---@return string[]?
            local function rd() return nil end
            local function f()
                local missing = rd()
                ---@cast missing string[]?
                if missing and missing[1] then return 1 end
                if missing and missing[2] then return 2 end
            end
            return f
        "#
        ));
    }

    #[test]
    fn test_integer_key_read_of_an_empty_table_literal_is_unknown_not_nil() {
        let mut ws = VirtualWorkspace::new();
        // Dynamic-key writes record no member, so an empty `{}` has no known shape: the string-key
        // read already says `unknown`; the integer-key read said `nil`.
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::NeedCheckNil,
            r#"
            local g = {}
            for y = 1, 3 do
                g[y] = {}
                for x = 1, 3 do
                    g[y][x] = ' '
                end
            end
            return g
        "#
        ));
    }

    #[test]
    fn test_numeric_for_len_bound_covers_a_vararg_table_literal() {
        let mut ws = VirtualWorkspace::new();
        // `{ ... }` is a table literal, not an array type; the `#targets` bound holds all the same.
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::NeedCheckNil,
            r#"
            ---@param ... fun(a: integer)
            local function tee(...)
                local targets = { ... }
                for i = 1, #targets do
                    targets[i](1)
                end
            end
            return tee
        "#
        ));
        // Outside such a bound the read still may be nil.
        assert!(!ws.has_no_diagnostic(
            DiagnosticCode::NeedCheckNil,
            r#"
            ---@param n integer
            ---@param ... fun(a: integer)
            local function tee(n, ...)
                local targets = { ... }
                for i = 1, n do
                    targets[i](1)
                end
            end
            return tee
        "#
        ));
    }

    #[test]
    fn test_dynamic_key_write_establishes_the_read() {
        // `t[k] = t[k] or {}` makes a later `t[k]` the assigned value on that path, as long as
        // neither `t[k]` nor `k` is written in between.
        let cases = [
            ("t[k] = t[k] or {}\nlocal b = t[k]\nb[#b + 1] = 'x'", 0),
            ("t[k] = {}\nlocal n = #t[k]", 0),
            (
                "if c then t[k] = {} else t[k] = { 'y' } end\nlocal n = #t[k]",
                0,
            ),
            ("t[k] = {}\nk = j\nlocal n = #t[k]", 1),
            ("t[k] = {}\nlocal n = #t[j]", 1),
            ("t[k] = {}\nt[j] = nil\nlocal n = #t[k]", 1),
            ("t[k] = maybe\nlocal n = #t[k]", 1),
            // A write in a loop in between is one more path, settled by its value.
            (
                "t[k] = {}\nfor _, s in ipairs(names) do t[k] = { s } end\nlocal n = #t[k]",
                0,
            ),
            (
                "t[k] = {}\nfor _ in ipairs(names) do t[k] = same(t[k]) end\nlocal n = #t[k]",
                0,
            ),
            (
                "t[k] = {}\nfor _ in ipairs(names) do local n = #t[k]\nt[k] = maybe end",
                1,
            ),
            // The header of a `for` is evaluated once, before its body; the condition of a `while` is not.
            ("if t[k] then for _ = 1, #t[k] do t[k] = maybe end end", 0),
            (
                "if t[k] then for _ in pairs({ #t[k] }) do t[k] = maybe end end",
                0,
            ),
            ("if t[k] then while #t[k] > 1 do t[k] = maybe end end", 1),
            ("if c then t[k] = {} end\nlocal n = #t[k]", 1),
        ];
        let wrong: Vec<_> = cases
            .iter()
            .filter_map(|(body, expected)| {
                let source = format!(
                    r#"
                    ---@generic T
                    ---@param x T
                    ---@return T
                    local function same(x) return x end
                    ---@param k string
                    ---@param j string
                    ---@param c boolean
                    ---@param maybe string[]?
                    local function f(k, j, c, maybe)
                        ---@type table<string, string[]?>
                        local t = {{}}
                        {body}
                    end
                    "#
                );
                let found = count_by_code(&check_source(&source), DiagnosticCode::NeedCheckNil);
                (found != *expected).then_some((body, found))
            })
            .collect();
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    /// A class's own method shadows an optional field of the same name that it inherits
    /// (#47: which-key `node:expand`, sidekick `tool:format`; upstream regression in fcc04166).
    #[test]
    fn test_own_method_shadows_inherited_optional_field() {
        let mut ws = VirtualWorkspace::new();
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::NeedCheckNil,
            r#"
            ---@class Cfg
            ---@field format? fun(s: string): string

            ---@class Tool: Cfg
            local M = {}
            M.__index = M

            ---@param s string
            ---@return string
            function M:format(s)
              return s
            end

            ---@param t Tool
            local function use(t)
              return t:format("x")
            end

            ---@type Tool
            local tool = setmetatable({}, M)
            print(tool:format("y"), use(tool))
            return M
            "#
        ));
        // A data write on the child's table does not shadow the parent's declared field: it stays
        // the declared type (diffview `GitAdapter.bootstrap = {…}` under `VCSAdapter`).
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::ParamTypeMismatch,
            r#"
            ---@class Ver
            ---@field major integer

            ---@class Boot
            ---@field version Ver

            ---@class Base
            ---@field bootstrap Boot

            ---@class Child: Base
            local Child = {}
            Child.bootstrap = { version = {} }

            ---@param v Ver
            local function check(v) end
            check(Child.bootstrap.version)
            return Child
            "#
        ));
    }

    /// A call that may return nothing is a nilable value where it is used as one (a prefix, an
    /// operand of arithmetic or `#`): its first result slot decides, as in the VM's operands.
    /// Read raw, `string|()` hid its nil (plenary `filetype.lua`, `s:find(..) + 1`).
    #[test]
    fn test_call_that_may_return_nothing_may_be_nil_as_a_value() {
        let mut ws = VirtualWorkspace::new();
        let maybe = r#"
            local function g(x)
              if x then
                return 1
              end
            end
        "#;
        for use_ in [
            "print(g(1).x)",
            "print(g(1) + 1)",
            "print(-g(1))",
            "print(#g(1))",
        ] {
            assert!(
                !ws.has_no_diagnostic(DiagnosticCode::NeedCheckNil, &format!("{maybe}\n{use_}")),
                "{use_}"
            );
        }
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::NeedCheckNil,
            r#"
            local function h()
              return 1
            end
            print(h() + 1, -h())
            "#
        ));
        // A name keeps its flow type: a local from a result list, guarded, is not nil again
        // (blink.cmp `docs.lua`, reduced; projecting names reported both operands on main).
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::NeedCheckNil,
            r#"
            --- @param lines string[]
            --- @return number?, number?
            function docs.get_code_block_range(lines, row)
            end
            function docs.extract_detail_from_doc(detail, documentation)
              local doc_lines = docs.split_lines(documentation)
              local code_block_start, code_block_end = docs.get_code_block_range(doc_lines, detail_line)
              if code_block_start ~= nil and code_block_end ~= nil then
                detail_lines = vim.list_slice(doc_lines, code_block_start + 1, code_block_end - 1)
              end
            end
            function docs.split_lines(text)
            end
            "#
        ));
    }

    fn nil_messages(source: &str) -> Vec<String> {
        check_source(source)
            .into_iter()
            .filter(|d| d.code == DiagnosticCode::NeedCheckNil)
            .map(|d| d.message)
            .collect()
    }

    /// A length is never nil, so arithmetic on it adds nothing: `#w - 1` reports `w`, not `#w`.
    #[test]
    fn test_arithmetic_on_length_reports_the_operand_once() {
        let source = r#"
            ---@param w string?
            local function f(w) return #w - 1 end
            return f
        "#;
        assert_eq!(nil_messages(source), vec!["w may be nil".to_string()]);
    }

    /// A call that may return nothing is a nilable arithmetic operand: its first result slot
    /// decides, as in the VM's operands. Read raw, `(integer?,integer?,string?...)` hid its nil
    /// (`s:find(..) + 1`), while the parenthesized `(s:find(..)) + 1` was reported.
    #[test]
    fn test_call_that_may_return_nothing_may_be_nil_as_an_operand() {
        let mut ws = VirtualWorkspace::new();
        let maybe = r#"
            local function g(x)
              if x then
                return 1
              end
            end
        "#;
        for use_ in ["print(g(1) + 1)", "print(-g(1))"] {
            assert!(
                !ws.has_no_diagnostic(DiagnosticCode::NeedCheckNil, &format!("{maybe}\n{use_}")),
                "{use_}"
            );
        }
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::NeedCheckNil,
            r#"
            local function h()
              return 1
            end
            print(h() + 1, -h())
            "#
        ));
        // A name keeps its flow type: a local from a result list, guarded, is not nil again
        // (blink.cmp `docs.lua`, reduced; projecting names reported both operands here).
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::NeedCheckNil,
            r#"
            --- @param lines string[]
            --- @return number?, number?
            function docs.get_code_block_range(lines, row)
            end
            function docs.extract_detail_from_doc(detail, documentation)
              local doc_lines = docs.split_lines(documentation)
              local code_block_start, code_block_end = docs.get_code_block_range(doc_lines, detail_line)
              if code_block_start ~= nil and code_block_end ~= nil then
                detail_lines = vim.list_slice(doc_lines, code_block_start + 1, code_block_end - 1)
              end
            end
            function docs.split_lines(text)
            end
            "#
        ));
    }

    /// A loop that writes `nil` to a `string?` local widens its read as loop-carried, and the
    /// widening once turned the `nil` inside `string?` into `unknown`: the read was `string`, so
    /// `stale:upper()` went unreported, guarded or not, where 0.25.1 and upstream report it
    /// (flow.md §7 W2, #72).
    #[test]
    fn test_loop_carried_nullable_keeps_its_nil() {
        let mut ws = VirtualWorkspace::new();
        for body in ["stale:upper()", "if run then stale:upper() end"] {
            assert!(
                !ws.has_no_diagnostic(
                    DiagnosticCode::NeedCheckNil,
                    &format!(
                        r#"
                        ---@param stale string?
                        ---@param run boolean
                        local function read(stale, run)
                            while run do
                                {body}
                                stale = nil
                            end
                        end
                        "#
                    ),
                ),
                "{body}"
            );
        }
        // Read after the loop: the nil of a bare local that a loop may not assign stays beside
        // an `any` value (lualine `utils/loader.lua:255`).
        let mut ws = VirtualWorkspace::new_with_init_std_lib();
        assert!(!ws.has_no_diagnostic(
            DiagnosticCode::ReturnTypeMismatch,
            r#"
            ---@param files string[]
            ---@return table
            local function load(files)
                local retval
                local found = false
                for _, file in ipairs(files) do
                    retval = dofile(file)
                    found = true
                end
                if not found then
                    retval = dofile(files[1])
                end
                return retval
            end
            "#,
        ));
    }

    /// The loop-carried kind of `to` in a `find` loop is `integer?`, not a widened `number`: the
    /// old `nil` -> `unknown` widening made `to + 1` a `number` and reported a fork-only
    /// `param-type-mismatch` on `s:find(p, to + 1)` (lazy.nvim `view/text.lua`, reduced; #72).
    #[test]
    fn test_loop_carried_find_pair_keeps_integer_kind() {
        let mut ws = VirtualWorkspace::new_with_init_std_lib();
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::ParamTypeMismatch,
            r#"
            ---@param s string
            ---@param p string
            local function f(s, p)
                local from, to = s:find(p)
                while from do
                    print(from + 1, to + 1)
                    from, to = s:find(p, to + 1)
                end
            end
            "#
        ));
    }

    /// A closure that only reads a local sees the value it has where the closure is created:
    /// `prefix` is a `string` by then, though its declaration is `string?` (neovim `vim/text.lua`
    /// `indent`, reduced; flow.md §7 W3, #72).
    #[test]
    fn test_closure_read_after_nil_is_ruled_out() {
        let mut ws = VirtualWorkspace::new_with_init_std_lib();
        let source = r#"
            ---@param text string
            ---@param tabs boolean
            local function f(text, tabs)
                local prefix = tabs and ' ' or nil
                for line in text:gmatch('[^\n]+') do
                    prefix = prefix and prefix or line:sub(1, 1)
                end
                prefix = prefix and prefix or ' '
                local function replace_line(line)
                    return prefix:rep(2) .. line
                end
                return (text:gsub('[^\n]+', replace_line))
            end
            "#;
        assert!(ws.has_no_diagnostic(DiagnosticCode::NeedCheckNil, source));
        assert!(ws.has_no_diagnostic(DiagnosticCode::ParamTypeMismatch, source));
    }

    /// #119: a length guard proves an element on a field as it does on a local, and a length that
    /// is not 0 is at least 1.
    #[test]
    fn test_length_guard_proves_element_of_local_and_field() {
        let mut wrong = Vec::new();
        for (body, clean) in [
            ("return #L == 1 and L[1].x", true),
            ("return #L > 0 and L[1].x", true),
            ("return 0 < #L and L[1].x", true),
            ("if #L >= 2 then return L[2].x end", true),
            ("return #L ~= 0 and L[1].x", true),
            ("return #L == 0 and 1 or L[1].x", true),
            ("if #L == 0 then return end return L[1].x", true),
            ("if #L < 1 then return end return L[1].x", true),
            ("if #L ~= 2 then return end return L[2].x", true),
            // A later, weaker guard keeps the earlier bound.
            ("return #L > 2 and #L ~= 0 and L[3].x", true),
            ("return #L > 0 and #L < 5 and L[1].x", true),
            // A later guard that contradicts the earlier one: the list has shrunk in between.
            (
                "if #L == 0 then return end if #L > 0 then return end return L[1].x",
                false,
            ),
            (
                "if #L < 2 then return end if #L == 1 then return L[2].x end",
                false,
            ),
            (
                "if #L < 2 then return end if #L == 1 then return L[1].x end",
                true,
            ),
            // Every path proves enough.
            (
                "if flag then if #L < 1 then return end else if #L < 2 then return end end return L[1].x",
                true,
            ),
            // True hits: some path proves too little.
            (
                "if flag then if #L < 1 then return end else if #L < 2 then return end end return L[2].x",
                false,
            ),
            (
                "if flag then if #L < 2 then return end else if #L < 1 then return end end return L[2].x",
                false,
            ),
            (
                "if flag then if #L == 0 then return end end return L[1].x",
                false,
            ),
            // True hits.
            ("return L[1].x", false),
            ("return #L == 1 and L[2].x", false),
            ("return #L ~= 1 and L[1].x", false),
            ("return #L == 0 and L[1].x", false),
            ("return #L < 5 and L[1].x", false),
            ("return #other > 0 and L[1].x", false),
            ("return #o.other > 0 and L[1].x", false),
            ("if #L > 0 then L = other return L[1].x end", false),
        ] {
            for list in ["r", "o.r", "o.sub.r"] {
                let source = format!(
                    r#"
                ---@class V
                ---@field x string
                ---@class O
                ---@field r V[]
                ---@field other V[]
                ---@field sub O
                ---@param r V[]
                ---@param other V[]
                ---@param o O
                ---@param flag boolean
                local function f(r, other, o, flag)
                    {}
                end
                return f
                "#,
                    body.replace('L', list)
                );
                let diagnostics = check_source(&source);
                let count = count_by_code(&diagnostics, DiagnosticCode::NeedCheckNil);
                if (count == 0) != clean {
                    wrong.push(format!("{list}: {body}: {count} hit(s)"));
                }
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    /// A length says nothing about the other values the list may hold, or about a later read of a
    /// field that stored it.
    #[test]
    fn test_length_guard_covers_only_the_guarded_array() {
        for body in [
            "if #o.r == 0 then o.r = {} end return o.r[1].x",
            "if #o.r < 1 then return end if flag then o.r = {} end return o.r[1].x",
            "if #r < 1 then return end A.t = { items = r } end function A.get() return A.t.items[1].x",
            "if #r < 1 then return end A.t = { r, r } end function A.get() return A.t[1][1].x",
        ] {
            let source = format!(
                r#"
                ---@class V
                ---@field x string
                ---@class O
                ---@field r V[]
                local A = {{}}
                ---@param r V[]
                ---@param o O
                ---@param flag boolean
                function A.set(r, o, flag)
                    {body}
                end
                return A
                "#
            );
            let diagnostics = check_source(&source);
            assert_eq!(
                count_by_code(&diagnostics, DiagnosticCode::NeedCheckNil),
                1,
                "{body}: {diagnostics:?}"
            );
        }
    }

    /// #124: a proved length of at least 1 proves `L[#L]`, the last element, as it proves `L[1]`: the length of a
    /// table is a border, so the element at a length above 0 exists. Only `#` of the indexed list itself counts.
    #[test]
    fn test_length_guard_proves_last_element() {
        let mut wrong = Vec::new();
        for (body, clean) in [
            ("return #L > 0 and L[#L].x", true),
            ("if #L < 1 then return end return L[#L].x", true),
            ("if #L == 0 then return end return L[(#L)].x", true),
            ("return #L >= 3 and L[#L].x", true),
            ("return #L == 1 and L[#L].x", true),
            ("while #L > 0 do local v = L[#L].x L[#L] = nil end", true),
            ("if #L < 2 then return end L[2] = nil return L[#L].x", true),
            // No proved length of at least 1, a shrink since, or not this list's length.
            ("return L[#L].x", false),
            ("return #L >= 0 and L[#L].x", false),
            ("return #L <= 3 and L[#L].x", false),
            (
                "if #L < 1 then return end table.remove(L) return L[#L].x",
                false,
            ),
            ("return #L > 0 and L[#L - 1].x", false),
            ("return #L > 0 and other[#L].x", false),
            ("return #other > 0 and L[#other].x", false),
            // `#L` is 0 exactly when `L[1]` is nil: a nil written there ends the proved length.
            ("if #L < 1 then return end L[1] = nil return L[#L].x", false),
            // Only that: the other elements a guard proved stay.
            (
                "if #L < 3 then return end L[1] = nil return L[2].x .. L[3].x",
                true,
            ),
            ("if #L < 3 then return end L[1] = nil return L[1].x", false),
            ("if #L < 3 then return end L[1] = nil return L[4].x", false),
            // The next pass of a loop starts after its body: a shrink or a new list there ends the length
            // proved before the loop, not the one proved inside it.
            (
                "if #L < 1 then return end while true do print(L[#L].x) table.remove(L) end",
                false,
            ),
            (
                "if #L < 1 then return end repeat print(L[#L].x) L[#L] = nil until #other > 5",
                false,
            ),
            (
                "if #L < 1 then return end for _ = 1, 9 do print(L[1].x) table.remove(L) end",
                false,
            ),
            (
                "if #L < 1 then return end for _ in pairs(o) do print(L[#L].x) L = other end",
                false,
            ),
            // What a closure made there does is not done by the statement that makes it.
            (
                "if #L < 1 then return end for _ = 1, 9 do print(L[#L].x) local cb = function() table.remove(L) end cb = nil end",
                true,
            ),
            ("while #L > 0 do print(L[#L].x) table.remove(L) end", true),
            (
                "if #L < 1 then return end for _ = 1, 9 do print(L[#L].x) end",
                true,
            ),
            (
                "if #L < 1 then return end for i = 1, 9 do print(L[#L].x) if i > 3 then table.remove(L) break end end",
                true,
            ),
            // A new list has not the old one's length.
            ("if #L < 1 then return end L = {} return L[#L].x", false),
            ("if #L < 1 then return end L = other return L[1].x", false),
        ] {
            for list in ["r", "o.r", "o.sub.r"] {
                let source = format!(
                    r#"
                ---@class V
                ---@field x string
                ---@class O
                ---@field r V[]
                ---@field sub O
                ---@param r V[]
                ---@param other V[]
                ---@param o O
                local function f(r, other, o)
                    {}
                end
                return f
                "#,
                    body.replace('L', list)
                );
                let diagnostics = check_source_with_std(&source);
                let count = count_by_code(&diagnostics, DiagnosticCode::NeedCheckNil);
                if (count == 0) != clean {
                    wrong.push(format!("{list}: {body}: {count} hit(s)"));
                }
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    /// #122, #128: a call that never returns ends its branch whether it is a local, a member
    /// (`mod.fail()`) or a method (`obj:fail()`), and on a field's merge as on a local's. A call
    /// that returns keeps its branch.
    #[test]
    fn test_never_returning_call_ends_its_branch() {
        let mut wrong = Vec::new();
        for (body, clean) in [
            ("if #n < 2 then mod.fail() end return n[1].b", true),
            ("if not v then mod.fail() end return v.b", true),
            ("if not v then obj:fail() end return v.b", true),
            ("if not o.v then fail() end return o.v.b", true),
            ("if not o.v then mod.fail() end return o.v.b", true),
            (
                "if c then o.v = nil fail() else o.v = { b = '' } end return o.v.b",
                true,
            ),
            (
                "if c then o.v = nil mod.fail() else o.v = { b = '' } end return o.v.b",
                true,
            ),
            // A call that returns, and no guard at all.
            ("if #n < 2 then mod.ok() end return n[1].b", false),
            ("if not v then mod.ok() end return v.b", false),
            ("if not v then obj:ok() end return v.b", false),
            ("if not o.v then ok() end return o.v.b", false),
            ("if not o.v then mod.ok() end return o.v.b", false),
            (
                "if c then o.v = nil ok() else o.v = { b = '' } end return o.v.b",
                false,
            ),
            ("return v.b", false),
            // A member that is reassigned, overloaded, read through an alias, or called as a
            // condition is not trusted to end its branch.
            ("if not v then rmod.fail() end return v.b", false),
            ("if not v then cmod.fail() end return v.b", false),
            ("if not v then omod.fail(true) end return v.b", false),
            ("if not v then alias.fail() end return v.b", false),
            // Nor is a member of a table that is replaced, or written by a computed key.
            ("if not v then tmod.fail() end return v.b", false),
            ("if not v then pmod.fail() end return v.b", false),
            ("if not v then kmod.fail() end return v.b", false),
            ("if not o.v then tmod.fail() end return o.v.b", false),
            (
                "if M.check() then print(1) else if not v then return end end return v.b",
                false,
            ),
        ] {
            let source = format!(
                r#"
                ---@class V
                ---@field b string
                ---@class O
                ---@field v V?
                local mod = {{}}
                ---@return never
                function mod.fail() error("x") end
                function mod.ok() end
                local obj = {{}}
                ---@return never
                function obj:fail() error("x") end
                function obj:ok() end
                ---@return never
                local function fail() error("x") end
                local function ok() end
                local rmod = {{}}
                ---@return never
                function rmod.fail() error("x") end
                rmod.fail = function() end
                local cmod = {{}}
                ---@return never
                function cmod.fail() error("x") end
                if os.getenv("X") then cmod.fail = function() end end
                local omod = {{}}
                ---@overload fun(soft: true): nil
                ---@param soft? boolean
                ---@return never
                function omod.fail(soft) error("x") end
                local tmod = {{}}
                ---@return never
                function tmod.fail() error("x") end
                tmod = {{ fail = function() end }}
                local pmod = {{}}
                ---@return never
                function pmod.fail() error("x") end
                pmod = require("no.such").patch(pmod)
                local kmod = {{}}
                ---@return never
                function kmod.fail() error("x") end
                for _, k in ipairs({{ "fail" }}) do kmod[k] = function() end end
                local other = {{}}
                function other.fail() end
                local alias = mod
                alias = other
                local M = {{}}
                function M.check() end
                M.check = function() return true end
                ---@param n V[]
                ---@param v V?
                ---@param o O
                ---@param c boolean
                local function f(n, v, o, c)
                    {body}
                end
                return f
                "#
            );
            let diagnostics = check_source_with_std(&source);
            let count = count_by_code(&diagnostics, DiagnosticCode::NeedCheckNil);
            if (count == 0) != clean {
                wrong.push(format!("{body}: {count} hit(s)"));
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    /// A shrink the code shows ends the length a guard proved (#127): `table.remove(L)`, and
    /// `L[k] = nil` with a key that is not a constant. A call that only gets the list keeps it.
    #[test]
    fn test_visible_shrink_ends_the_length_guard() {
        let mut wrong = Vec::new();
        for (body, clean) in [
            (
                "if #L < 1 then return end table.remove(L) return L[1].x",
                false,
            ),
            (
                "if #L < 1 then return end table.remove(L, 1) return L[1].x",
                false,
            ),
            (
                "if #L < 1 then return end local v = table.remove(L) return L[1].x",
                false,
            ),
            ("if #L < 1 then return end L[#L] = nil return L[1].x", false),
            ("if #L < 1 then return end L[i] = nil return L[1].x", false),
            ("if #L < 1 then return end L[1] = nil return L[1].x", false),
            (
                "if #L < 1 then return end if flag then table.remove(L) end return L[1].x",
                false,
            ),
            (
                "if #L < 2 then return end table.remove(L) return #L > 0 and L[2].x",
                false,
            ),
            // The guard comes after the shrink, or proves again after it.
            (
                "table.remove(L) if #L < 1 then return end return L[1].x",
                true,
            ),
            (
                "if #L < 1 then return end table.remove(L) if #L < 1 then return end return L[1].x",
                true,
            ),
            (
                "if #L < 2 then return end table.remove(L) return #L > 0 and L[1].x",
                true,
            ),
            // Not a shrink, or not of this list.
            (
                "if #L < 1 then return end table.remove(other) return L[1].x",
                true,
            ),
            (
                "if #L < 1 then return end other[#other] = nil return L[1].x",
                true,
            ),
            (
                "if #L < 1 then return end table.insert(L, L[1]) return L[1].x",
                true,
            ),
            ("if #L < 1 then return end L[i] = L[1] return L[1].x", true),
            ("if #L < 2 then return end L[2] = nil return L[1].x", true),
            ("if #L < 1 then return end cb(L) return L[1].x", true),
            (
                "if #L < 1 then return end local g = function() table.remove(L) end return L[1].x, g",
                true,
            ),
            (
                "if #L < 1 then return end cb = function() table.remove(L) end return L[1].x",
                true,
            ),
            (
                "if #L < 1 then return end local t = { remove = cb } t.remove(L) return L[1].x",
                true,
            ),
        ] {
            for list in ["r", "o.r", "o.sub.r"] {
                let source = format!(
                    r#"
                ---@class V
                ---@field x string
                ---@class O
                ---@field r V[]
                ---@field sub O
                ---@param r V[]
                ---@param other V[]
                ---@param o O
                ---@param i integer
                ---@param flag boolean
                ---@param cb fun(l: V[])
                local function f(r, other, o, i, flag, cb)
                    {}
                end
                return f
                "#,
                    body.replace('L', list)
                );
                let diagnostics = check_source_with_std(&source);
                let count = count_by_code(&diagnostics, DiagnosticCode::NeedCheckNil);
                if (count == 0) != clean {
                    wrong.push(format!("{list}: {body}: {count} hit(s)"));
                }
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    /// A loop that replaces what holds the list ends the length proved before it, as one that
    /// replaces the list does: the next pass reads another list.
    #[test]
    fn test_a_loop_replacing_the_lists_owner_ends_the_length_guard() {
        for (guard, body, hits) in [
            ("#o.r", "print(o.r[1].x) o = p", 1),
            ("#o.sub.r", "print(o.sub.r[1].x) o.sub = p", 1),
            ("#o.sub.r", "print(o.sub.r[1].x) o = p", 1),
            ("#o.r", "print(o.r[1].x) p = o", 0),
            ("#o.r", "print(o.r[1].x) o = p break", 0),
        ] {
            let source = format!(
                r#"
            ---@class V
            ---@field x string
            ---@class O
            ---@field r V[]
            ---@field sub O
            ---@param o O
            ---@param p O
            local function f(o, p)
                if {guard} < 1 then return end
                for _ = 1, 9 do {body} end
            end
            return f
            "#
            );
            let diagnostics = check_source(&source);
            assert_eq!(
                count_by_code(&diagnostics, DiagnosticCode::NeedCheckNil),
                hits,
                "{body}: {diagnostics:?}"
            );
        }
    }

    /// Code in a branch its literal condition never takes keeps its types: only a merge drops it.
    #[test]
    fn test_dead_literal_branch_keeps_types_inside() {
        let diagnostics = check_source(
            r#"
            ---@class O
            ---@field f fun()
            ---@param f fun()
            ---@param o O
            local function g(f, o)
                if false then f() o.f() end
                if true then return 1 else f() o.f() end
            end
            return g
            "#,
        );
        assert_eq!(
            count_by_code(&diagnostics, DiagnosticCode::CallNonCallable),
            0,
            "{diagnostics:?}"
        );
    }

    /// The same guard on `self`, with the field also written in another method.
    #[test]
    fn test_length_guard_on_self_field_written_elsewhere() {
        for (body, hits) in [
            ("return #self.r > 0 and self.r[1].x", 0),
            ("return self.r[1].x", 1),
        ] {
            let source = format!(
                r#"
            ---@class V
            ---@field x string
            ---@class O
            ---@field r V[]
            local O = {{}}
            ---@param list V[]
            function O:reset(list) self.r = list end
            function O:first() {body} end
            return O
            "#
            );
            let diagnostics = check_source(&source);
            assert_eq!(
                count_by_code(&diagnostics, DiagnosticCode::NeedCheckNil),
                hits,
                "{body}: {diagnostics:?}"
            );
        }
    }

    /// An optional list needs its own nil guard before the length guard.
    #[test]
    fn test_length_guard_on_optional_field() {
        for (body, hits) in [
            ("return o.q and #o.q > 0 and o.q[1].x", 0),
            ("return o.q and o.q[1].x", 1),
        ] {
            let source = format!(
                r#"
            ---@class V
            ---@field x string
            ---@class O
            ---@field q? V[]
            ---@param o O
            local function f(o)
                {body}
            end
            return f
            "#
            );
            let diagnostics = check_source(&source);
            assert_eq!(
                count_by_code(&diagnostics, DiagnosticCode::NeedCheckNil),
                hits,
                "{body}: {diagnostics:?}"
            );
        }
    }

    /// `function f() end` on a local declared before it gives the local its value, as `f = function() end`
    /// does (#135).
    #[test]
    fn test_function_statement_assigns_a_declared_local() {
        for (body, hits) in [
            ("local f\nfunction f(n) return n end\nf(1)", 0),
            ("local f, _g\nfunction f(n) return n end\nf(1)", 0),
            // An annotated local keeps its declared type, without the nil.
            (
                "---@type (fun(n: integer): integer)?\nlocal f\nfunction f(n) return n end\nf(1)",
                0,
            ),
            (
                "local f\nif c then function f() end else function f() end end\nf()",
                0,
            ),
            ("local f\nif c then function f() end end\nf()", 1),
            ("local f\nfunction f() end\nif c then f = nil end\nf()", 1),
        ] {
            let source =
                format!("---@param c boolean\nlocal function run(c)\n{body}\nend\nreturn run");
            let diagnostics = check_source(&source);
            assert_eq!(
                count_by_code(&diagnostics, DiagnosticCode::NeedCheckNil),
                hits,
                "{body}: {diagnostics:#?}"
            );
        }
    }
}
