#[cfg(test)]
mod test {
    use crate::{DiagnosticCode, LuaType, VirtualWorkspace};

    #[test]
    fn test_pcall_return() {
        let mut ws = VirtualWorkspace::new_with_init_std_lib();

        ws.def(
            r#"
        a, b = pcall(string.rep, "a", 1000000000)
        "#,
        );

        let ty = ws.expr_ty("b");
        let expected = ws.ty("string");
        assert_eq!(ty, expected);
    }

    #[test]
    fn test_unpack_return() {
        let mut ws = VirtualWorkspace::new_with_init_std_lib();

        ws.def(
            r#"
        a, b, c = table.unpack({1, 2, 3})
        "#,
        );

        let a_ty = ws.expr_ty("a");
        let b_ty = ws.expr_ty("b");
        let c_ty = ws.expr_ty("c");
        let a_expected = ws.expr_ty("1");
        let b_expected = ws.expr_ty("2");
        let c_expected = ws.expr_ty("3");
        assert_eq!(a_ty, a_expected);
        assert_eq!(b_ty, b_expected);
        assert_eq!(c_ty, c_expected);
    }

    #[test]
    fn test_assert_return() {
        let mut ws = VirtualWorkspace::new_with_init_std_lib();

        ws.def(
            r#"
        ---@return string?
        ---@return string?
        function cwd() end

        a, b = assert(cwd())
        "#,
        );

        let a_ty = ws.expr_ty("a");
        let b_ty = ws.expr_ty("b");
        let a_expected = ws.ty("string");
        let b_expected = ws.ty("string?");
        assert_eq!(a_ty, a_expected);
        assert_eq!(b_ty, b_expected);
    }

    #[test]
    fn test_issue_237() {
        let mut ws = VirtualWorkspace::new_with_init_std_lib();

        assert!(ws.has_no_diagnostic(
            DiagnosticCode::UnbalancedAssignments,
            r#"
        local fmt = ""
        local scol, ecol, match, key, time_fmt = fmt:find('(<([^:>]+):?([^>]*)>)')
        "#,
        ));
    }

    #[test]
    fn test_issue_244() {
        let mut ws = VirtualWorkspace::new_with_init_std_lib();
        ws.def(
            r#"
        ---@return string
        local function foo()
            return "ok"
        end
        ok, err = pcall(foo)
        "#,
        );

        let err_ty = ws.expr_ty("err");
        let expected = ws.ty("string");
        assert_eq!(err_ty, expected);
    }

    #[test]
    fn test_issue_1540_multi_return_initializer_slots() {
        let mut ws = VirtualWorkspace::new();
        ws.def(
            r#"
        local function impl()
            return nil, "err"
        end

        first = impl()
        first2, second2 = impl()
        "#,
        );

        assert_eq!(ws.expr_ty("first"), ws.ty("nil"));
        assert_eq!(ws.expr_ty("first2"), ws.ty("nil"));
        assert_eq!(ws.expr_ty("second2"), ws.ty("string"));
    }

    #[test]
    fn test_issue_342() {
        let mut ws = VirtualWorkspace::new();
        ws.def(
            r#"
        function bar()
            local a, b = foo()
            e = b
        end

        --- @return string, integer
        function foo() end
        "#,
        );

        let e_ty = ws.expr_ty("e");
        let expected = ws.ty("integer");
        assert_eq!(e_ty, expected);
    }

    /// An empty table literal is an empty array: passing `{}` (or a local still holding `{}`) to a
    /// `number[]` / `T[]` parameter keeps the call's return types, slot by slot.
    #[test]
    fn test_empty_table_to_array_param_keeps_returns() {
        let mut ws = VirtualWorkspace::new();
        ws.def(
            r#"
        ---@param xs number[]
        ---@return string text
        ---@return number median
        local function spread(xs) return 'a', 1 end

        ---@generic T
        ---@param xs T[]
        ---@return string text
        ---@return number count
        local function count(xs) return 'a', 1 end

        local t = {}
        local a1, b1 = spread({})
        local a2, b2 = spread(t)
        local a3, b3 = count({})
        A1, B1, A2, B2, A3, B3 = a1, b1, a2, b2, a3, b3
        "#,
        );

        let string = ws.ty("string");
        let number = ws.ty("number");
        for (a, b) in [("A1", "B1"), ("A2", "B2"), ("A3", "B3")] {
            assert_eq!(ws.expr_ty(a), string, "{a}");
            assert_eq!(ws.expr_ty(b), number, "{b}");
        }
    }

    /// `{}` says nothing about an element type: a `V[]` parameter given it binds `V` to `any`,
    /// not `unknown` (which would type every later callback parameter `unknown`).
    #[test]
    fn test_empty_table_binds_array_element_to_any() {
        let mut ws = VirtualWorkspace::new();
        ws.def(
            r#"
        ---@class Box<T>
        ---@overload fun<V>(src: V[]): Box<V>
        local Box = {}

        B = Box({})
        "#,
        );

        assert_eq!(ws.expr_ty("B"), ws.ty("Box<any>"));
    }

    /// A call whose argument mismatches its parameter still assigns its returns slot by slot,
    /// never the whole return list to every target.
    #[test]
    fn test_mismatched_call_assigns_return_slots() {
        let mut ws = VirtualWorkspace::new();
        ws.def(
            r#"
        ---@param y number
        ---@return string text
        ---@return number count
        local function two(y) return 'a', 1 end

        ---@param y number
        ---@return string text
        local function one(y) return 'a' end

        local a1, b1 = two('x')
        local a2, b2 = one('x')
        A1, B1, A2, B2 = a1, b1, a2, b2
        "#,
        );

        assert_eq!(ws.expr_ty("A1"), ws.ty("string"));
        assert_eq!(ws.expr_ty("B1"), ws.ty("number"));
        assert_eq!(ws.expr_ty("A2"), ws.ty("string"));
        // Upstream #1547: a target past a single declared return is a missing value, `nil`.
        assert_eq!(ws.expr_ty("B2"), ws.ty("nil"));
    }

    /// A field assigned from a multi-return local has that local's slot type, not the whole list.
    #[test]
    fn test_field_from_multi_return_local_has_slot_type() {
        let mut ws = VirtualWorkspace::new();
        ws.def(
            r#"
        ---@return any result
        ---@return string? err
        ---@return string output
        local function captured() end

        local result, err, output = captured()
        local payload = {}
        payload.output = output
        P = payload.output
        "#,
        );

        assert_eq!(ws.expr_ty("P"), ws.ty("string"));
    }

    /// A member assigned a call holds the call's FIRST value (`M.ok = detect()`), as a local does:
    /// the member's own type, which `t.x = v` checks are made against, is not the whole list.
    #[test]
    fn test_member_assigned_call_holds_first_value() {
        use emmylua_parser::{LuaAstNode, LuaIndexExpr};

        let mut ws = VirtualWorkspace::new();
        let file_id = ws.def(
            r#"
        ---@return boolean ok
        ---@return string why
        local function detect() end

        ---@param n number
        ---@return boolean ok
        ---@return string why
        local function probe(n) end

        local M = {}
        M.ok = detect()
        M.bad = probe('x')
        "#,
        );
        let model = ws.analysis.semantic_model(file_id);
        // `M.bad`'s call matches no candidate: the VM gives up and the database types the member.
        for index_expr in model.chunk().expect("chunk").descendants::<LuaIndexExpr>() {
            let member_id = model
                .resolve_member(&index_expr)
                .and_then(|resolved| resolved.member_id)
                .expect("member");
            assert_eq!(
                model.type_of_member(&member_id),
                Some(LuaType::Boolean),
                "{}",
                index_expr.syntax().text()
            );
        }
    }

    /// A multi-return call as the last argument spreads over the remaining params, so a
    /// generic `T` param binds to its FIRST value: `id(f())` is `f()`'s first value only.
    #[test]
    fn test_generic_param_binds_first_value_of_trailing_call() {
        let mut ws = VirtualWorkspace::new();
        ws.def(
            r#"
        ---@return integer?, string?
        local function f() end

        ---@generic T
        ---@param act T
        ---@param msg? string
        ---@return T
        local function id(act, msg) return act end

        local a, b = id(f())
        A = a
        B = b
        "#,
        );

        assert_eq!(ws.expr_ty("A"), ws.ty("integer?"));
        assert_eq!(ws.expr_ty("B"), LuaType::Any);
    }

    /// A single-value callback return (`fun(): V`) binds `V` to the FIRST value the actual
    /// function returns, not its whole pack: with `string.gmatch`'s `fun(): string?...`,
    /// `V` is `string?`.
    #[test]
    fn test_callback_single_return_binds_first_value() {
        let mut ws = VirtualWorkspace::new();
        ws.def(
            r#"
        ---@return fun(): string?...
        local function iter() end

        ---@generic V
        ---@param f fun(): V
        ---@return V
        local function first(f) end

        local a, b = first(iter())
        A = a
        B = b
        "#,
        );

        assert_eq!(ws.expr_ty("A"), ws.ty("string?"));
        assert_eq!(ws.expr_ty("B"), LuaType::Any);
    }
}
