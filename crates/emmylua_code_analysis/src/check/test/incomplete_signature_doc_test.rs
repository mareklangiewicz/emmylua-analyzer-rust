#[cfg(test)]
mod tests {
    use crate::LuaType;

    use crate::{DiagnosticCode, VirtualWorkspace};

    #[test]
    fn test_290() {
        let mut ws = VirtualWorkspace::new();
        ws.enable_full_diagnostic();

        assert!(ws.has_no_diagnostic(
            DiagnosticCode::IncompleteSignatureDoc,
            r#"
                ---@param a string
                local function foo(_, a)
                    _ = a
                end
            "#
        ));
    }

    #[test]
    fn test_return() {
        let mut ws = VirtualWorkspace::new();
        ws.enable_full_diagnostic();

        assert!(!ws.has_no_diagnostic(
            DiagnosticCode::IncompleteSignatureDoc,
            r#"
            local c = function(x, y)
                return x + y
            end
            "#
        ));

        assert!(!ws.has_no_diagnostic(
            DiagnosticCode::IncompleteSignatureDoc,
            r#"
            local function do_add(x, y)
                return x + y
            end
            "#
        ));

        assert!(ws.has_no_diagnostic(
            DiagnosticCode::IncompleteSignatureDoc,
            r#"
            local function noop()
            end
            "#
        ));

        assert!(!ws.has_no_diagnostic(
            DiagnosticCode::IncompleteSignatureDoc,
            r#"
            ---@param p number
            local function FLPR3(p, e)
                return 0
            end
            "#
        ));

        assert!(!ws.has_no_diagnostic(
            DiagnosticCode::IncompleteSignatureDoc,
            r#"
            ---@param p number
            local function FLPR3(p)
                return 0
            end
            "#
        ));

        assert!(!ws.has_no_diagnostic(
            DiagnosticCode::IncompleteSignatureDoc,
            r#"
            --- function without param signature
            local function FLPR3(p)
                return 0
            end
            "#
        ));

        assert!(!ws.has_no_diagnostic(
            DiagnosticCode::IncompleteSignatureDoc,
            r#"

                ---@class Test
                local Test = {}

                ---@param test Test
                function Test:add(test, c)
                end
            "#
        ));
    }

    #[test]
    fn test_return_overload() {
        let mut ws = VirtualWorkspace::new();
        ws.enable_full_diagnostic();

        assert!(ws.has_no_diagnostic(
            DiagnosticCode::IncompleteSignatureDoc,
            r#"
            ---@return_overload true, integer
            ---@return_overload false, string
            local function f()
                return true, 1
            end
            "#
        ));

        assert!(!ws.has_no_diagnostic(
            DiagnosticCode::IncompleteSignatureDoc,
            r#"
            ---@return_overload true, integer
            ---@return_overload false, string
            local function f()
                return true, 1, "extra"
            end
            "#
        ));
    }

    #[test]
    fn test_named_return_overload_rows_count_all_slots() {
        let mut ws = VirtualWorkspace::new();
        ws.enable_full_diagnostic();

        assert!(ws.has_no_diagnostic(
            DiagnosticCode::IncompleteSignatureDoc,
            r#"
            ---@return_overload file
            ---@return_overload nil, string err, integer errcode
            local function f()
                return nil, "err", 1
            end
            "#
        ));

        assert!(!ws.has_no_diagnostic(
            DiagnosticCode::IncompleteSignatureDoc,
            r#"
            ---@return_overload file
            ---@return_overload nil, string err, integer errcode
            local function f()
                return nil, "err", 1, "extra"
            end
            "#
        ));
    }

    #[test]
    fn test_variadic_return_overload_does_not_trigger_incomplete_signature_doc() {
        let mut ws = VirtualWorkspace::new();
        ws.enable_full_diagnostic();

        assert!(ws.has_no_diagnostic(
            DiagnosticCode::IncompleteSignatureDoc,
            r#"
            ---@return_overload true, integer...
            ---@return_overload false, string
            local function f()
                return true, 1, 2, 3, 4
            end
            "#
        ));
    }

    #[test]
    fn test_global() {
        let mut ws = VirtualWorkspace::new();
        ws.enable_full_diagnostic();

        assert!(!ws.has_no_diagnostic(
            DiagnosticCode::MissingGlobalDoc,
            r#"
                function FLPR1()
                end
            "#
        ));

        assert!(!ws.has_no_diagnostic(
            DiagnosticCode::MissingGlobalDoc,
            r#"
                ---
                function FLPR1(a)
                end
            "#
        ));
        assert!(!ws.has_no_diagnostic(
            DiagnosticCode::MissingGlobalDoc,
            r#"
                ---
                function FLPR1()
                    return 1
                end
            "#
        ));

        assert!(ws.has_no_diagnostic(
            DiagnosticCode::MissingGlobalDoc,
            r#"
                ---
                function FLPR2()
                end
            "#
        ));
    }

    #[test]
    fn test_incomplete_signature_doc_no_param_no_return() {
        let mut ws = VirtualWorkspace::new();
        ws.enable_full_diagnostic();

        assert!(ws.has_no_diagnostic(
            DiagnosticCode::IncompleteSignatureDoc,
            r#"
                local function a()
                end
            "#
        ));
    }

    #[test]
    fn test_nested_closure_returns_do_not_count_for_outer() {
        let mut ws = VirtualWorkspace::new();
        ws.enable_full_diagnostic();

        // `outer` has no params and returns nothing itself: the documented inner function's return is not its own.
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::IncompleteSignatureDoc,
            r#"
                local function outer()
                    ---@return integer
                    local function inner()
                        return 1
                    end
                    inner()
                end
            "#
        ));

        // `outer` documents its one return; the inner function's two returns are not checked against it.
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::IncompleteSignatureDoc,
            r#"
                ---@return integer
                local function outer()
                    ---@return integer
                    ---@return integer
                    local function inner()
                        return 1, 2
                    end
                    return (inner())
                end
            "#
        ));
    }

    #[test]
    fn test_inline_closures_are_not_declarations() {
        let mut ws = VirtualWorkspace::new();
        ws.enable_full_diagnostic();

        // A closure passed as an argument, stored in a table constructor or returned has no declaration
        // to carry a doc comment; only `function`/`local function` statements and the values of
        // local/assign statements are checked.
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::IncompleteSignatureDoc,
            r#"
                pcall(function(a) return a end)
                local handlers = { on_line = function(line) return line end }
                local mt = setmetatable({}, { __call = function(_, x) return x end })
                ---@return fun(o: any): any
                local function make()
                    return function(o) return o end
                end
                return handlers, mt, make
            "#
        ));

        assert!(!ws.has_no_diagnostic(
            DiagnosticCode::IncompleteSignatureDoc,
            r#"
                local t = {}
                t.m = function(x) return x end
            "#
        ));
    }

    /// A closure that implements a declared field (`self.next = function(s)`, a subclass
    /// overriding a `---@field init fun(...)`) is documented by that field (0.25.1 parity).
    #[test]
    fn test_declared_member_implementation_needs_no_comment() {
        let mut ws = VirtualWorkspace::new();
        ws.enable_full_diagnostic();

        assert!(ws.has_no_diagnostic(
            DiagnosticCode::IncompleteSignatureDoc,
            r#"
                ---@class Box
                ---@field next fun(s: any): any the pull
                local Box = {}

                ---@return Box self it
                function Box:wrap()
                    local next = self.next
                    self.next = function(s)
                        return next(s)
                    end
                    return self
                end
            "#
        ));
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::IncompleteSignatureDoc,
            r#"
                ---@class Base
                ---@field init fun(self: Base, name?: string) ctor
                local Base = {}
                ---@class Sub : Base
                local Sub = {}
                function Sub:init(name) self.name = name end
            "#
        ));
        // Control: an undeclared member of a class still needs its comment.
        assert!(!ws.has_no_diagnostic(
            DiagnosticCode::IncompleteSignatureDoc,
            r#"
                ---@class Other
                local Other = {}
                function Other:make(name) return name end
            "#
        ));
    }

    /// A plain description comment is a comment: the `@param`/`@return` checks run instead of
    /// "Missing comment" (0.25.1 parity).
    #[test]
    fn test_description_only_comment_counts() {
        let mut ws = VirtualWorkspace::new();
        ws.enable_full_diagnostic();

        assert!(ws.has_no_diagnostic(
            DiagnosticCode::IncompleteSignatureDoc,
            r#"
                local M = {}
                ---Return all arguments unchanged.
                function M.id(...) return ... end
                return M
            "#
        ));
        // Control: a named param still needs its `@param` under a plain comment.
        assert!(!ws.has_no_diagnostic(
            DiagnosticCode::IncompleteSignatureDoc,
            r#"
                local M = {}
                ---Double it.
                function M.twice(x) return x end
                return M
            "#
        ));
    }

    /// A trailing `...` may be zero values, so `return x, ...` fits one `@return`.
    #[test]
    fn test_trailing_vararg_return_counts_its_minimum() {
        let mut ws = VirtualWorkspace::new();
        ws.enable_full_diagnostic();

        assert!(ws.has_no_diagnostic(
            DiagnosticCode::IncompleteSignatureDoc,
            r#"
                ---@param x integer the x
                ---@return integer x it
                local function step(x, ...)
                    return x, ...
                end
                return step
            "#
        ));
        // Control: a fixed second value still needs its `@return`.
        assert!(!ws.has_no_diagnostic(
            DiagnosticCode::IncompleteSignatureDoc,
            r#"
                ---@param x integer the x
                ---@return integer x it
                local function step2(x)
                    return x, x
                end
                return step2
            "#
        ));
    }

    /// Without a comment, a non-global function is reported only when its signature cannot be
    /// inferred: a parameterless helper with returns is fine (0.25.1 parity).
    #[test]
    fn test_inferable_undocumented_local_needs_no_comment() {
        let mut ws = VirtualWorkspace::new();
        ws.enable_full_diagnostic();

        assert!(ws.has_no_diagnostic(
            DiagnosticCode::IncompleteSignatureDoc,
            r#"
                local n = 0
                local function fire()
                    n = n + 1
                    return n
                end
                return fire
            "#
        ));
    }

    /// A trailing comment of an earlier statement is not the function's comment.
    #[test]
    fn test_trailing_comment_of_previous_statement_is_not_attached() {
        let mut ws = VirtualWorkspace::new();
        ws.enable_full_diagnostic();

        assert!(ws.has_no_diagnostic(
            DiagnosticCode::IncompleteSignatureDoc,
            r#"
                ---@class E
                local E = {}
                ---@param self E it
                function E.throw(self) error(self) end -- error() takes any value

                function E:loc() return 'here' end
                return E
            "#
        ));
    }

    /// An override's parameters past a declared `fun(self: Base, ...: any)` field's fixed ones
    /// take the vararg's type, so `function Sub:init(name, id)` is typed by the field.
    #[test]
    fn test_override_params_typed_by_declared_vararg() {
        let mut ws = VirtualWorkspace::new();
        ws.enable_full_diagnostic();

        assert!(ws.has_no_diagnostic(
            DiagnosticCode::IncompleteSignatureDoc,
            r#"
                ---@class Base
                ---@field init fun(self: Base, ...: any) ctor
                local Base = {}
                ---@class Sub : Base
                local Sub = {}
                function Sub:init(name, id) self.name = name; self.id = id end
            "#
        ));
        // A nested owner path (`function M.Sub:init`) finds the field through its prefix's type.
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::IncompleteSignatureDoc,
            r#"
                ---@class NBase
                ---@field init fun(self: NBase, ...: any) ctor
                local NBase = {}
                local M = {}
                ---@class NSub : NBase
                ---@type NSub
                M.Sub = setmetatable({}, { __index = NBase })
                function M.Sub:init(name, id) self.name = name; self.id = id end
                return M
            "#
        ));
        // Control: a fixed-arity field gives no type past its last parameter.
        assert!(!ws.has_no_diagnostic(
            DiagnosticCode::IncompleteSignatureDoc,
            r#"
                ---@class Base2
                ---@field init fun(self: Base2, name: string) ctor
                local Base2 = {}
                ---@class Sub2 : Base2
                local Sub2 = {}
                function Sub2:init(name, id) self.name = name; self.id = id end
            "#
        ));
    }
    /// A variadic main `@return` (`---@return any ...`) has no upper bound (0.25.1 parity), so any
    /// number of returned values fits it.
    #[test]
    fn test_variadic_doc_return_has_no_limit() {
        let mut ws = VirtualWorkspace::new();
        ws.enable_full_diagnostic();

        assert!(ws.has_no_diagnostic(
            DiagnosticCode::IncompleteSignatureDoc,
            r#"
                ---@param x integer the x
                ---@return any ... the values
                local function var(x)
                    if x then return 1, 2 end
                    return nil, 'e'
                end
                return var
            "#
        ));
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::IncompleteSignatureDoc,
            r#"
                ---@param x integer the x
                ---@return integer first
                ---@return string... rest
                local function var2(x)
                    return x, 'a', 'b', 'c'
                end
                return var2
            "#
        ));
        // Control: a non-variadic `@return any` still bounds the count to one.
        assert!(!ws.has_no_diagnostic(
            DiagnosticCode::IncompleteSignatureDoc,
            r#"
                ---@param x integer the x
                ---@return any v the value
                local function fixed(x)
                    return x, x
                end
                return fixed
            "#
        ));
    }

    /// An undocumented function that forwards a call into a `require`d module returns what that
    /// call returns, seen from any file: `delay` forwards `sleep`, which forwards `suspend`.
    #[test]
    fn test_cross_file_forwarded_variadic_return() {
        let mut ws = VirtualWorkspace::new();
        ws.def_file(
            "susp.lua",
            r#"
            local S = {}
            ---@param x integer
            ---@return any ...
            function S.suspend(x) return x end
            return S
        "#,
        );
        ws.def_file(
            "slp.lua",
            r#"
            local susp = require 'susp'
            local V = {}
            ---@param x integer
            function V.sleep(x) return susp.suspend(x) end
            return V
        "#,
        );
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::IncompleteSignatureDoc,
            r#"
            local slp = require 'slp'
            local M = {}
            ---@param x integer
            function M.delay(x) return slp.sleep(x) end
            return M
            "#
        ));
    }

    /// The same forward, typed: a caller in a third file sees the forwarded `integer`.
    #[test]
    fn test_cross_file_forwarded_call_return_type() {
        let mut ws = VirtualWorkspace::new();
        ws.def_file(
            "one.lua",
            "local O = {}\n---@return integer\nfunction O.get() return 1 end\nreturn O\n",
        );
        ws.def_file(
            "fwd.lua",
            "local one = require 'one'\nlocal F = {}\nfunction F.get() return one.get() end\nreturn F\n",
        );
        let ty = ws.expr_ty("require('fwd').get()");
        assert_eq!(ws.humanize_type(ty), "integer");
    }

    /// A generic factory in another file: the call's shell does not bind the callee's `V`, so a
    /// local holding the result must not read as `Box<V>` with `V` a stray name.
    #[test]
    fn test_cross_file_generic_factory_does_not_leak_its_generic() {
        let mut ws = VirtualWorkspace::new();
        ws.def_file(
            "box.lua",
            r#"
            ---@class Box<T>
            ---@field v T
            local Box = {}
            ---@generic V
            ---@param v V
            ---@return Box<V>
            function Box.from(v) return setmetatable({ v = v }, { __index = Box }) end
            return Box
        "#,
        );
        // The shell is what a caller falls back to when the VM cannot type the call (luagnd's
        // `Seq.from`), so check the shell itself.
        let file_id = ws.def_file(
            "use.lua",
            "local Box = require 'box'\nlocal b = Box.from(1)\n",
        );
        let model = ws.analysis.semantic_model(file_id);
        let decl = model
            .file_facts()
            .expect("facts")
            .decls
            .iter()
            .find(|d| d.name == "b")
            .expect("decl b")
            .id
            .clone();
        let shell = model.analysis().decl_type(file_id, decl).expect("shell");
        assert!(
            !format!("{shell:?}").contains("Generic(\"V\")"),
            "leaked the callee's generic: {shell:?}"
        );
    }

    /// A closure stored at a nested path (`L.out.to = function(line)`) takes its params from the
    /// field it is stored in, as one stored through a one-level path does.
    #[test]
    fn test_nested_member_closure_params_from_field() {
        fn param_type(ws: &mut VirtualWorkspace, file: &str, src: &str) -> String {
            let file_id = ws.def_file(file, src);
            let model = ws.analysis.semantic_model(file_id);
            let facts = model.file_facts().expect("facts");
            let decl = facts
                .decls
                .iter()
                .find(|decl| decl.name == "line")
                .expect("param decl")
                .id
                .clone();
            let ty = model.type_of_decl(&decl).unwrap_or(LuaType::Unknown);
            ws.humanize_type(ty)
        }
        let mut ws = VirtualWorkspace::new();
        let decl =
            "local L = { out = { to = nil } } ---@type { out: { to: fun(line: string)? } }\n";
        let assigned = format!("{decl}L.out.to = function(line) return line end\n");
        assert_eq!(param_type(&mut ws, "a.lua", &assigned), "string");
        let declared = format!("{decl}function L.out.to(line) return line end\n");
        assert_eq!(param_type(&mut ws, "f.lua", &declared), "string");
        // Across files, the shape luagnd's `gradle.out.to = function(line)` has.
        ws.def_file(
            "reg.lua",
            "local out = { to = nil } ---@type { to: fun(line: string)? }\nlocal M = { out = out }\nreturn M\n",
        );
        let required = "local reg = require 'reg'\nreg.out.to = function(line) return line end\n";
        assert_eq!(param_type(&mut ws, "r.lua", required), "string");
        // No field to take them from: still undocumented.
        ws.enable_check(DiagnosticCode::IncompleteSignatureDoc);
        assert!(!ws.has_no_diagnostic(
            DiagnosticCode::IncompleteSignatureDoc,
            "local N = { out = {} }\nN.out.to = function(line) return line end\n"
        ));
    }

    /// A function that only forwards a call is not typed by the callee's main signature when the
    /// callee has overloads, nor by its body when its class declares the field (#139).
    #[test]
    fn test_forward_keeps_overloads_and_declared_fields() {
        let mut ws = VirtualWorkspace::new();
        let svc = r#"
            ---@class Svc
            ---@field get fun(k: string): string?
            ---@field opt? fun(): integer?
            ---@field two fun(): string?, integer
            ---@field same fun<T>(x: T): T
            ---@field bare function
            local Svc = {}
            function Svc.get(k) return "x" end
            function Svc.opt() return 1 end
            function Svc.two() return "x", 1 end
            function Svc.same(x) return 1 end
            function Svc.bare() return 1 end
            ---@overload fun(a: string): string
            ---@param a integer
            ---@return integer
            function Svc.id(a) return a end
            function Svc.plain() return 1 end
            "#;
        let forwards = r#"
            local F = {}
            function F.get() return Svc.get("k") end
            function F.opt() return Svc.opt() end
            function F.two() return Svc.two() end
            function F.same() return Svc.same("k") end
            function F.bare() return Svc.bare() end
            function F.id() return Svc.id("x") end
            function F.plain() return Svc.plain() end
            return F
            "#;
        ws.def_file("svc.lua", &format!("{svc}\nreturn Svc"));
        ws.def_file(
            "across.lua",
            &format!("local Svc = require 'svc'\n{forwards}"),
        );
        ws.def_file(
            "within.lua",
            &format!("{svc}\n{forwards}").replace("Svc", "Own"),
        );
        for module in ["across", "within"] {
            let got = ["get", "opt", "two", "same", "bare", "id", "plain"].map(|name| {
                let ty = ws.expr_ty(&format!("require('{module}').{name}()"));
                format!("{name}: {}", ws.humanize_type(ty))
            });
            assert_eq!(
                got,
                [
                    "get: string?",
                    "opt: integer?",
                    "two: string?",
                    "same: unknown",
                    "bare: integer",
                    "id: unknown",
                    "plain: integer",
                ],
                "{module}"
            );
        }
    }

    /// The same in the file of the call, where the caller's checks read the forwarded type.
    #[test]
    fn test_forward_in_one_file_reports_no_false_hit() {
        let mut ws = VirtualWorkspace::new();
        let source = r#"
            local A = {}
            ---@overload fun(a: string): string
            ---@param a integer
            ---@return integer
            function A.id(a) return a end
            ---@class SvcOne
            ---@field get fun(k: string): string?
            local Svc = {}
            function Svc.get(k) return "x" .. k end
            local function fwd_id() return A.id("x") end
            local function fwd_get() return Svc.get("k") end
            ---@type string
            local id = fwd_id()
            local get = fwd_get()
            if get then print(get, id) end
            "#;
        assert!(ws.has_no_diagnostic(DiagnosticCode::AssignTypeMismatch, source));
        assert!(ws.has_no_diagnostic(DiagnosticCode::UnnecessaryIf, source));
    }
}
