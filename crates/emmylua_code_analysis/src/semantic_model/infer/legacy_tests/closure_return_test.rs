#[cfg(test)]
mod test {
    use crate::{DiagnosticCode, VirtualWorkspace};

    fn assert_inferred_return_without_nil(code: &str) {
        let mut ws = VirtualWorkspace::new();

        ws.def(code);

        let ty = ws.expr_ty("result");
        let expected = ws.ty("integer");
        assert_eq!(ty, expected);
    }

    #[test]
    fn test_flow() {
        let mut ws = VirtualWorkspace::new_with_init_std_lib();

        ws.def(
            r#"
        --- @return string[] stdout
        --- @return string? stderr
        local function foo() end

        --- @param _a string[]
        local function bar(_a) end

        local a = {}

        a = foo()

        b = a
        "#,
        );
        let ty = ws.expr_ty("b");
        let expected = ws.ty("string[]");
        assert_eq!(ty, expected);
    }

    #[test]
    fn test_issue_265() {
        let mut ws = VirtualWorkspace::new();

        assert!(ws.has_no_diagnostic(
            DiagnosticCode::ReturnTypeMismatch,
            r#"
        local function bar()
            return ''
        end

        --- @return integer
        function foo()
            return bar() --[[@as integer]]
        end

        "#,
        ));
    }

    #[test]
    fn test_issue_464() {
        let mut ws = VirtualWorkspace::new();
        assert!(!ws.has_no_diagnostic_in_namespace(
            DiagnosticCode::ReturnTypeMismatch,
            r#"
                ---@class D31
                ---@field func? fun(a:number, b:string):number

                ---@type D31
                local f = {
                    func = function(a, b)
                        return "a"
                    end,
                }
        "#,
        ));

        assert!(ws.has_no_diagnostic_in_namespace(
            DiagnosticCode::ReturnTypeMismatch,
            r#"
                ---@class D31
                ---@field func? fun(a:number, b:string):number

                ---@type D31
                local f = {
                    func = function(a, b)
                        return a
                    end,
                }
        "#,
        ));
    }

    #[test]
    fn test_inferred_return_preserves_never() {
        let mut ws = VirtualWorkspace::new();

        ws.def(
            r#"
        ---@return { y: number } & { y: string }
        local function impossible() end

        local function f()
            return impossible().y
        end

        result = f()
        "#,
        );

        assert_eq!(ws.expr_ty("result"), ws.ty("never"));
    }

    #[test]
    fn test_member_doc_return_preserves_never() {
        let mut ws = VirtualWorkspace::new();

        ws.def(
            r#"
        ---@return { y: number } & { y: string }
        local function impossible() end

        ---@class ClosureTest
        ---@field e fun(): never
        ---@field e fun(): never
        local Test

        function Test.e()
            return impossible().y
        end

        result = Test.e()
        "#,
        );

        assert_eq!(ws.expr_ty("result"), ws.ty("never"));
    }

    #[test]
    fn test_inferred_return_from_truthy_loops() {
        for code in [
            r#"
        local function f()
            while true do
                return 1
            end
        end

        result = f()
        "#,
            r#"
        local function f()
            while (true) do
                return 1
            end
        end

        result = f()
        "#,
            r#"
        local function f()
            while 1 == 1 do
                return 1
            end
        end

        result = f()
        "#,
            r#"
        local function f()
            while 1 do
                return 1
            end
        end

        result = f()
        "#,
            r#"
        local function f()
            while {} do
                return 1
            end
        end

        result = f()
        "#,
            r#"
        local function f()
            repeat
                return 1
            until true
        end

        result = f()
        "#,
            r#"
        local function f()
            repeat
                return 1
            until 1 == 1
        end

        result = f()
        "#,
            r#"
        local function f()
            repeat
                return 1
            until "done"
        end

        result = f()
        "#,
            r#"
        local function f()
            repeat
                return 1
            until function() end
        end

        result = f()
        "#,
            r#"
        local function f(a)
            repeat
                if a then
                    return 1
                end
            until true

            return 2
        end

        result = f()
        "#,
        ] {
            assert_inferred_return_without_nil(code);
        }
    }

    #[test]
    fn test_inferred_return_from_truthy_ifs() {
        for code in [
            r#"
        local function f()
            if 1 == 1 then
                return 1
            end
        end

        result = f()
        "#,
            r#"
        local function f()
            if 1 then
                return 1
            end
        end

        result = f()
        "#,
            r#"
        local function f()
            if {} then
                return 1
            end
        end

        result = f()
        "#,
            r#"
        local function f()
            if "done" then
                return 1
            end
        end

        result = f()
        "#,
        ] {
            assert_inferred_return_without_nil(code);
        }
    }

    #[test]
    fn test_inferred_return_from_infinite_repeat_does_not_assume_nil() {
        assert_inferred_return_without_nil(
            r#"
        local function f(a)
            repeat
                if a then
                    return 1
                end
            until false
        end

        result = f()
        "#,
        );
    }

    #[test]
    fn test_inferred_return_from_truthy_while_with_break_before_return() {
        assert_inferred_return_without_nil(
            r#"
        local function f(done)
            while true do
                if done then
                    break
                end
            end

            return 1
        end

        result = f()
        "#,
        );
    }

    #[test]
    fn test_inferred_return_from_infinite_repeat_with_break_before_return() {
        assert_inferred_return_without_nil(
            r#"
        local function f(done)
            repeat
                if done then
                    break
                end
            until false

            return 1
        end

        result = f()
        "#,
        );
    }

    #[test]
    fn test_return_flow_keeps_local_while_call_condition_dynamic() {
        let mut ws = VirtualWorkspace::new();

        ws.def(
            r#"
        local should_enter_loop = function()
            return true
        end

        local function f()
            while should_enter_loop() do
                return 1
            end

            return ""
        end

        result = f()
        "#,
        );

        let ty = ws.expr_ty("result");
        let expected = ws.ty("integer|string");
        assert_eq!(ty, expected);
    }

    #[test]
    fn test_return_flow_keeps_global_if_call_condition_dynamic() {
        let mut ws = VirtualWorkspace::new();

        ws.def(
            r#"
        function should_take_branch()
            return true
        end

        local function f()
            if should_take_branch() then
                return 1
            else
                return ""
            end
        end

        result = f()
        "#,
        );

        let ty = ws.expr_ty("result");
        let expected = ws.ty("integer|string");
        assert_eq!(ty, expected);
    }

    #[test]
    fn test_inferred_return_rows_keep_missing_slots_and_final_calls() {
        let mut ws = VirtualWorkspace::new();
        ws.def(
            r#"
            local function tail() return 'text' end
            ---@param flag boolean
            local function choose(flag)
                if flag then return 1 end
                return 1, tail()
            end
            first, second = choose(true)
            "#,
        );

        assert_eq!(ws.expr_ty("first"), ws.ty("integer"));
        assert_eq!(ws.expr_ty("second"), ws.ty("string|nil"));
    }

    /// A return of an unknown value is an alternative like the others (#107): the known returns
    /// alone would be narrower than what the function gives.
    #[test]
    fn test_inferred_return_keeps_an_unknown_alternative() {
        let mut ws = VirtualWorkspace::new_with_init_std_lib();
        ws.def(
            r#"
            ---@type boolean
            local flag

            local function untyped(p) if flag then return nil end return p end
            ---@param p any
            local function any(p) if flag then return nil end return p end
            local function text(p) if flag then return 'x' end return p end
            local function rows(p) if flag then return nil, 'err' end return p end
            local function falls(p) if flag then return p end end
            local function only(p) if flag then return p end return p end
            ---@param p string
            local function typed(p) if flag then return nil end return p end

            -- a recursive call adds nothing
            local function fact(n) if flag then return 1 end return n * fact(n - 1) end
            local M = {}
            function M.count(n) if flag then return 1 end return M.count(n - 1) end

            r_untyped = untyped(1)
            r_any = any(1)
            r_text = text(1)
            r_rows, r_err = rows(1)
            r_falls = falls(1)
            r_only = only(1)
            r_typed = typed('')
            r_fact = fact(1)
            r_count = M.count(1)
            "#,
        );
        let got: Vec<String> = [
            "r_untyped",
            "r_any",
            "r_text",
            "r_rows",
            "r_err",
            "r_falls",
            "r_only",
            "r_typed",
            "r_fact",
            "r_count",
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
                "r_untyped: unknown?",
                "r_any: any?",
                "r_text: (\"x\"|unknown)",
                "r_rows: unknown?",
                "r_err: \"err\"?",
                "r_falls: unknown?",
                "r_only: unknown",
                "r_typed: string?",
                "r_fact: (1|number)",
                "r_count: 1",
            ]
        );
    }

    #[test]
    fn test_length_return_is_the_length_not_the_operand() {
        // The index-time return typer handled `not` and `-` but passed `#t` and `~x` through as
        // their operands, so `return #self.items` returned `string[]`.
        let mut ws = VirtualWorkspace::new_with_init_std_lib();
        ws.def(
            r#"
            ---@param t string[]
            function len_of(t) return #t end

            ---@class LenBox
            ---@field items string[]
            ---@field __len fun(self: LenBox): string
            LenBox = {}
            function LenBox:count() return #self.items end
            ---@param box LenBox
            function box_len(box) return #box end

            ---@param x integer
            function bnot_of(x) return ~x end

            ---@type LenBox
            local box
            plain = len_of({})
            method = box:count()
            overloaded = box_len(box)
            flipped = bnot_of(1)
            "#,
        );
        // `__len` is the VM's to resolve; the index-time typer leaves it unknown, not `LenBox`.
        let ty = |ws: &mut VirtualWorkspace, name| {
            let ty = ws.expr_ty(name);
            ws.humanize_type(ty)
        };
        assert_eq!(
            [
                ty(&mut ws, "plain"),
                ty(&mut ws, "method"),
                ty(&mut ws, "overloaded"),
                ty(&mut ws, "flipped")
            ],
            ["integer", "integer", "unknown", "integer"]
        );
    }

    #[test]
    fn test_return_of_a_field_chain_reads_the_fields_type_not_a_same_named_method() {
        // `self.sub.name` with `sub` only a `---@field`: the index-time typer could not walk
        // `.sub` through local `A`'s runtime tables and looked `name` up on `A`, finding `A:name`.
        let mut ws = VirtualWorkspace::new_with_init_std_lib();
        ws.def(
            r#"
            ---@class ChainSub
            ---@field name string
            ---@field label string

            ---@class ChainA
            ---@field sub ChainSub
            local A = {}
            function A:name() return self.sub.name end
            function A:label() return self.sub.label end

            ---@type ChainA
            local a
            named = a:name()
            labelled = a:label()
            "#,
        );
        assert_eq!(ws.expr_ty("named"), ws.ty("string"));
        assert_eq!(ws.expr_ty("labelled"), ws.ty("string"));
    }

    /// A value that the expression itself is computed from adds nothing to it: a counter in a field
    /// has the type of its other operands. That of a local may be unknown, but it is not nil.
    #[test]
    fn test_logical_self_reference_converges() {
        let mut ws = VirtualWorkspace::new();
        ws.def(
            r#"
            local S = {}
            local count, idx, buf
            local function next_id() count = count and count + 1 or 1 return count end
            local function step() idx = idx and idx < 3 and idx + 1 or 1 return idx end
            local function get_buf() buf = buf and buf.valid and buf or {} return buf end
            local function bump() S.n = S.n and S.n + 1 or 1 return S.n end
            local function depth(n) return n.p and depth(n.p) + 1 or 0 end

            r_next_id = next_id()
            r_step = step()
            r_get_buf = get_buf()
            r_bump = bump()
            r_depth = depth({})
            "#,
        );
        let expected = [("r_bump", "integer"), ("r_depth", "integer")];
        let got = expected.map(|(name, _)| {
            let ty = ws.expr_ty(name);
            (name, ws.humanize_type(ty))
        });
        assert_eq!(got, expected.map(|(name, ty)| (name, ty.to_string())));
        for name in ["r_next_id", "r_step", "r_get_buf"] {
            let ty = ws.expr_ty(name);
            assert!(!ty.is_nullable(), "{name}: {ty:?}");
        }
    }
}
