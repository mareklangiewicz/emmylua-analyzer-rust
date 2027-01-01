#[cfg(test)]
mod test {
    use std::{ops::Deref, sync::Arc};

    use crate::check;
    use crate::{DiagnosticCode, VirtualWorkspace};

    #[test]
    fn flag_values_do_not_own_the_runtime_table_fields() {
        use crate::check::test::{check_source, count_by_code};
        let diagnostics = check_source(
            r#"
            ---@enum (flags) Mode
            local Bits = { Read = 1 }
            ---@alias Also Mode
            ---@param mask Mode
            ---@param alias Also
            local function f(mask, alias)
                return mask.Read, alias.Read, Bits.Read
            end
        "#,
        );
        assert_eq!(
            count_by_code(&diagnostics, DiagnosticCode::UndefinedField),
            2
        );
    }

    #[test]
    fn flag_values_are_numeric_keys() {
        let mut ws = VirtualWorkspace::new();
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::UndefinedField,
            r#"
                ---@enum (flags) Mode
                local Bits = { Read = 1, Write = 4 }
                ---@param items string[]
                ---@param names table<integer, string>
                ---@param numbers table<number, string>
                ---@param value Mode
                local function lookup(items, names, numbers, value)
                    local key = Bits.Read
                    return items[Bits.Read], names[Bits.Read | Bits.Write], numbers[key], items[value]
                end
            "#,
        ));
    }

    #[test]
    fn test_1() {
        let mut ws = VirtualWorkspace::new();
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::UndefinedField,
            r#"
                ---@generic V
                ---@param t {[any]: V}
                ---@return fun(tbl: any):int, V
                function ipairs(t) end

                ---@type {[integer]: string|table}
                local a = {}

                for i, extendsName in ipairs(a) do
                    print(extendsName.a)
                end
            "#
        ));
    }

    #[test]
    fn test() {
        let mut ws = VirtualWorkspace::new();
        assert!(!ws.has_no_diagnostic(
            DiagnosticCode::UndefinedField,
            r#"
                ---@class diagnostic.test3
                ---@field private a number

                ---@type diagnostic.test3
                local test = {}

                local b = test.b
            "#
        ));

        assert!(!ws.has_no_diagnostic(
            DiagnosticCode::UndefinedField,
            r#"
                ---@class diagnostic.test3
                ---@field private a number
                local Test3 = {}

                local b = Test3.b
            "#
        ));
    }

    #[test]
    fn test_enum() {
        let mut ws = VirtualWorkspace::new();
        assert!(!ws.has_no_diagnostic(
            DiagnosticCode::UndefinedField,
            r#"
                ---@enum diagnostic.enum
                local Enum = {
                    A = 1,
                }

                local enum_b = Enum["B"]
            "#
        ));
    }
    #[test]
    fn test_issue_194() {
        let mut ws = VirtualWorkspace::new_with_init_std_lib();
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::UndefinedField,
            r#"
            local a ---@type 'A'
            local _ = a:lower()
            "#
        ));
    }

    #[test]
    fn test_issue_917() {
        let mut ws = VirtualWorkspace::new();
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::UndefinedField,
            r#"
                ---@alias Required917<T> { [K in keyof T]: T[K]; }

                ---@alias SomeMap917 { some_int?: integer, some_str?: string }

                ---@type Required917<SomeMap917>
                local a

                local _ = a.some_int
            "#
        ));
    }

    #[test]
    fn test_adjacent_alias_generic_scope_for_mapped_type() {
        let mut ws = VirtualWorkspace::new();
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::InjectField,
            r#"
                ---@alias AA<T> true
                ---@alias FakePartial<T> {[P in keyof T]?: T[P]; }

                ---@type FakePartial<{[1]:boolean}>
                local tmp
                tmp[1] = nil
            "#
        ));
    }

    #[test]
    fn test_any_key() {
        let mut ws = VirtualWorkspace::new_with_init_std_lib();
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::UndefinedField,
            r#"
                ---@class LogicalOperators
                local logicalOperators <const> = {}

                ---@param key any
                local function test(key)
                    print(logicalOperators[key])
                end
            "#
        ));
    }

    #[test]
    fn test_class_key_to_class_key() {
        let mut ws = VirtualWorkspace::new();

        assert!(!ws.has_no_diagnostic(
            DiagnosticCode::UndefinedField,
            r#"
                --- @type table<string, integer>
                local FUNS = {}

                ---@class D10.AAA

                ---@type D10.AAA
                local Test1

                local a = FUNS[Test1]
            "#
        ));

        assert!(ws.has_no_diagnostic(
            DiagnosticCode::UndefinedField,
            r#"
                ---@generic K, V
                ---@param t table<K, V> | V[] | {[K]: V}
                ---@return fun(tbl: any):K, std.NotNull<V>
                local function pairs(t) end

                ---@class D11.AAA
                ---@field name string
                ---@field key string
                local AAA = {}

                ---@type D11.AAA
                local a

                for k, v in pairs(AAA) do
                    if not a[k] then
                        -- a[k] = v
                    end
                end
            "#
        ));
    }

    #[test]
    fn test_2() {
        let mut ws = VirtualWorkspace::new();

        assert!(ws.has_no_diagnostic(
            DiagnosticCode::UndefinedField,
            r#"
                local function sortCallbackOfIndex()
                    ---@type table<string, integer>
                    local indexMap = {}
                    return function(v)
                        return -indexMap[v]
                    end
                end
            "#
        ));
    }

    #[test]
    fn test_index_key_define() {
        let mut ws = VirtualWorkspace::new();

        assert!(ws.has_no_diagnostic(
            DiagnosticCode::UndefinedField,
            r#"
                local Flags = {
                    A = {},
                }

                ---@class (constructor) RefImpl
                local a = {
                    [Flags.A] = true,
                }

                print(a[Flags.A])
            "#
        ));
    }

    #[test]
    fn test_issue_292() {
        let mut ws = VirtualWorkspace::new();

        assert!(ws.has_no_diagnostic(
            DiagnosticCode::UndefinedField,
            r#"
            --- @type {head:string}[]?
            local b
            ---@diagnostic disable-next-line: need-check-nil
            _ = b[1].head == 'b'
            "#
        ));
    }

    #[test]
    fn test_issue_317() {
        let mut ws = VirtualWorkspace::new();
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::UndefinedField,
            r#"
                --- @class A
                --- @field [string] string
                --- @field [integer] integer
                local foo = {}

                local bar = foo[1]
            "#
        ));
    }

    #[test]
    fn test_issue_345() {
        let mut ws = VirtualWorkspace::new();
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::UndefinedField,
            r#"
                --- @class C
                --- @field a string
                --- @field b string

                local scope --- @type 'a'|'b'

                local m --- @type C

                a = m[scope]
        "#
        ));
        let ty = ws.expr_ty("a");
        let expected = ws.ty("string");
        assert_eq!(ty, expected);
    }

    #[test]
    fn test_index_key_by_string() {
        let mut ws = VirtualWorkspace::new();
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::UndefinedField,
            r#"
            ---@enum (key) K1
            local apiAlias = {
                Unit         = 'unit_entity',
            }

            ---@type string?
            local cls
            local a = apiAlias[cls]
        "#
        ));

        assert!(ws.has_no_diagnostic(
            DiagnosticCode::UndefinedField,
            r#"
            ---@enum (key) K2
            local apiAlias = {
                Unit         = 'unit_entity',
            }

            ---@type string?
            local cls
            local a = apiAlias["1" .. cls]
        "#
        ));

        assert!(!ws.has_no_diagnostic(
            DiagnosticCode::UndefinedField,
            r#"
            ---@enum K3
            local apiAlias = {
                Unit         = 'unit_entity',
            }

            ---@type string?
            local cls
            local a = apiAlias["Unit1"]
        "#
        ));
    }

    #[test]
    fn test_local_table_not_bound_to_earlier_class() {
        let mut ws = VirtualWorkspace::new();
        // A `---@class` earlier in the file does not own every later local table literal.
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::UndefinedField,
            r#"
            ---@class Case
            ---@field raw fun(input: any): any

            ---@type Case
            local one = {
                raw = function(t)
                    local out = {}
                    out[#out + 1] = t
                    return out
                end,
            }

            local function collect(t)
                local out = {}
                for i = 1, #t do
                    out[#out + 1] = t[i]
                end
                return out
            end
        "#
        ));
    }

    #[test]
    fn test_unknown_type() {
        let mut ws = VirtualWorkspace::new();
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::UndefinedField,
            r#"
                local function test(...)
                    local args = { ... }
                    local a = args[1]
                end
        "#
        ));

        assert!(ws.has_no_diagnostic(
            DiagnosticCode::InjectField,
            r#"
                local function test(...)
                    local args = { ... }
                    args[1] = 1
                end
        "#
        ));
    }

    #[test]
    fn test_g() {
        let mut ws = VirtualWorkspace::new();
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::UndefinedField,
            r#"
                print(_G['game_lua_files'])
        "#
        ));
    }

    #[test]
    fn test_def() {
        let mut ws = VirtualWorkspace::new();
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::InjectField,
            r#"
                ---@class ECABind
                Bind = {}

                ---@class ECAFunction
                ---@field call_name string
                local M = {}

                ---@param func function
                function M:call(func)
                    Bind[self.call_name] = function(...)
                        return
                    end
                end
        "#
        ));
    }

    #[test]
    fn test_enum_1() {
        let mut ws = VirtualWorkspace::new();
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::UndefinedField,
            r#"
                ---@enum (key) UnitAttr
                local UnitAttr = {
                    ['hp_cur'] = 'hp_cur',
                    ['mp_cur'] = 1,
                }

                ---@param name UnitAttr
                local function get(name)
                    local a = UnitAttr[name]
                end
        "#
        ));
    }

    #[test]
    fn test_enum_2() {
        let mut ws = VirtualWorkspace::new();
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::UndefinedField,
            r#"
            ---@enum AbilityType
            local AbilityType = {
                HIDE    = 0,
                NORMAL  = 1,
                ['隐藏'] = 0,
                ['普通'] = 1,
            }

            ---@alias AbilityTypeAlias
            ---| '隐藏'
            ---| '普通'


            ---@param name AbilityType | AbilityTypeAlias
            local function get(name)
                local a = AbilityType[name]
            end
        "#
        ));
    }

    #[test]
    fn test_enum_3() {
        let mut ws = VirtualWorkspace::new();
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::UndefinedField,
            r#"
            ---@enum (key) PlayerAttr
            local PlayerAttr = {}

            ---@param key PlayerAttr
            local function add(key)
                local a = PlayerAttr[key]
            end
        "#
        ));
    }

    #[test]
    fn test_enum_alias() {
        let mut ws = VirtualWorkspace::new();
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::UndefinedField,
            r#"
                ---@enum EA
                A = {
                    ['GAME_INIT'] = "ET_GAME_INIT",
                }

                ---@enum EB
                B = {
                    ['GAME_PAUSE'] = "ET_GAME_PAUSE",
                }

                ---@alias EventName EA | EB

                ---@class Event
                local event = {}
                event.ET_GAME_INIT = {}
                event.ET_GAME_PAUSE = {}


                ---@param name EventName
                local function test(name)
                    local a = event[name]
                end
        "#
        ));
    }

    #[test]
    fn test_userdata() {
        let mut ws = VirtualWorkspace::new();
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::UndefinedField,
            r#"
            ---@type any
            local value
            local tp = type(value)

            if tp == 'userdata' then
                ---@cast value userdata
                if value['type'] then
                end
            end
        "#
        ));
    }

    #[test]
    fn test_has_nil() {
        let mut ws = VirtualWorkspace::new();
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::UndefinedField,
            r#"

                ---@type table<string, boolean>
                local includedNameMap = {}

                ---@param name? string
                local function a(name)
                    if not includedNameMap[name] then
                    end
                end
        "#
        ));
    }

    #[test]
    fn test_super_integer() {
        let mut ws = VirtualWorkspace::new();
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::UndefinedField,
            r#"
            ---@type table<integer, string>
            local t = {}

            ---@class NewKey: integer

            ---@type NewKey
            local key = 1

            local a = t[key]

        "#
        ));
    }

    #[test]
    fn test_generic_super() {
        let mut ws = VirtualWorkspace::new();
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::UndefinedField,
            r#"
            ---@generic Super: string
            ---@param super? `Super`
            local function declare(super)
                ---@type table<string, string>
                local config

                local superClass = config[super]
            end
        "#
        ));
    }

    /// An object-type constraint keeps its fields (optional ones included), as the VM reads it.
    #[test]
    fn test_generic_object_constraint_field() {
        let mut ws = VirtualWorkspace::new();
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::UndefinedField,
            r#"
            ---@generic T: { address?: string, at: { x: number } }
            ---@param win T
            local function addr(win)
                print(win.address, win.at.x)
            end
        "#
        ));
        assert!(!ws.has_no_diagnostic(
            DiagnosticCode::UndefinedField,
            r#"
            ---@generic T: { address?: string }
            ---@param win T
            local function addr(win)
                print(win.title)
            end
        "#
        ));
    }

    /// A param's generic is its own signature's, also nested (`T[]`): a same-named `T` declared
    /// earlier in the file with another constraint does not apply.
    #[test]
    fn test_nested_generic_param_uses_own_constraint() {
        let mut ws = VirtualWorkspace::new();
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::UndefinedField,
            r#"
            ---@class HasAddr
            ---@field addr string
            ---@class HasAt
            ---@field at integer

            ---@generic T: HasAddr
            ---@param wins T[]
            local function first_addr(wins)
                local w = wins[1]
                if w then print(w.addr) end
            end

            ---@generic T: HasAt
            ---@param wins T[]
            local function first_at(wins)
                local w = wins[1]
                if w then print(w.at) end
            end

            ---@generic T: { pos?: { x: number } }
            ---@param wins T[]
            local function first_pos(wins)
                local w = wins[1]
                if w then print(w.pos) end
            end
        "#
        ));
        assert!(!ws.has_no_diagnostic(
            DiagnosticCode::UndefinedField,
            r#"
            ---@generic T: { pos?: { x: number } }
            ---@param wins T[]
            local function first_pos(wins)
                local w = wins[1]
                if w then print(w.nope) end
            end
        "#
        ));
    }

    #[test]
    fn test_generic_constraint_unknown_field() {
        let mut ws = VirtualWorkspace::new();
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::UndefinedField,
            r#"
            ---@class Animal
            ---@field name string
            ---@field age integer

            ---@generic T: Animal
            ---@param animal T
            ---@return T
            function checkAnimal(animal)
                local a = animal.name
            end
        "#
        ));

        assert!(!ws.has_no_diagnostic(
            DiagnosticCode::UndefinedField,
            r#"
            ---@class Animal
            ---@field name string
            ---@field age integer

            ---@generic T: Animal
            ---@param animal T
            ---@return T
            function checkAnimal(animal)
                local a = animal.test
            end
        "#
        ));

        assert!(ws.has_no_diagnostic(
            DiagnosticCode::UndefinedField,
            r#"
            ---@generic T
            ---@param value T
            local function checkValue(value)
                local a = value.test
            end
        "#
        ));

        assert!(ws.has_no_diagnostic(
            DiagnosticCode::UndefinedField,
            r#"
            ---@generic K: string
            ---@param key K
            local function readStringKey(key)
                ---@type table<string, string>
                local values
                local value = values[key]
            end
        "#
        ));

        assert!(!ws.has_no_diagnostic(
            DiagnosticCode::UndefinedField,
            r#"
            ---@generic K: string
            ---@param key K
            local function readIntegerKey(key)
                ---@type table<integer, string>
                local values
                local value = values[key]
            end
        "#
        ));

        assert!(ws.has_no_diagnostic(
            DiagnosticCode::UndefinedField,
            r#"
            ---@generic K
            ---@param key K
            local function readUnknownKey(key)
                ---@type table<integer, string>
                local values
                local value = values[key]
            end
        "#
        ));
    }

    #[test]
    fn test_ref_field() {
        let mut ws = VirtualWorkspace::new();
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::UndefinedField,
            r#"
                ---@enum ReactiveFlags
                local ReactiveFlags = {
                    IS_REF = { '<IS_REF>' },
                }
                local IS_REF = ReactiveFlags.IS_REF

                ---@class ObjectRefImpl
                local ObjectRefImpl = {}

                function ObjectRefImpl.new()
                    ---@class (constructor) ObjectRefImpl
                    local self = {
                        [IS_REF] = true, -- 标记为ref
                    }
                end

                ---@param a ObjectRefImpl
                local function name(a)
                    local c = a[IS_REF]
                end
        "#
        ));
    }

    #[test]
    fn test_string_add_enum_key() {
        let mut ws = VirtualWorkspace::new();
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::UndefinedField,
            r#"
                ---@class py.GameAPI
                GameAPI = {}

                function GameAPI.get_kv_pair_value_unit_entity(handle, key) end

                function GameAPI.get_kv_pair_value_unit_name() end

                ---@enum(key) KV.SupportTypeEnum
                local apiAlias = {
                    Unit         = 'unit_entity',
                    UnitKey      = 'unit_name',
                }

                ---@param lua_type 'boolean' | 'number' | 'integer' | 'string' | 'table' | KV.SupportTypeEnum
                ---@return any
                local function kv_load_from_handle(lua_type)
                    local alias = apiAlias[lua_type]
                    local api = GameAPI['get_kv_pair_value_' .. alias]
                end
        "#
        ));
    }

    #[test]
    fn test_global_arg_override() {
        let mut ws = VirtualWorkspace::new_with_init_std_lib();
        let mut emmyrc = ws.analysis.emmyrc.deref().clone();
        emmyrc.strict.meta_override_file_define = false;
        ws.analysis.update_config(Arc::new(emmyrc));

        ws.def(
            r#"
        ---@class py.Dict

        ---@return py.Dict
        local function lua_get_start_args() end

        ---@type table<string, string>
        arg = lua_get_start_args()
        "#,
        );
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::UndefinedField,
            r#"
            local function isDebuggerValid()
                if arg['lua_multi_mode'] == 'true' then
                end
            end
        "#
        ));
    }

    #[test]
    fn test_if_1() {
        let mut ws = VirtualWorkspace::new();
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::UndefinedField,
            r#"
            ---@type table<int, string>
            local arg = {}
            if arg['test'] == 'true' then
            end
        "#
        ));
    }

    #[test]
    fn test_enum_field_1() {
        let mut ws = VirtualWorkspace::new();
        ws.def(
            r#"
                ---@enum Enum
                local Enum = {
                    a = 1,
                }
        "#,
        );
        assert!(!ws.has_no_diagnostic(
            DiagnosticCode::UndefinedField,
            r#"
                ---@param p Enum
                function func(p)
                    local x1 = p.a
                end
        "#
        ));

        assert!(!ws.has_no_diagnostic(
            DiagnosticCode::UndefinedField,
            r#"
                ---@param p Enum
                function func(p)
                    local x1 = p
                    local x2 = x1.a
                end
        "#
        ));

        assert!(!ws.has_no_diagnostic(
            DiagnosticCode::UndefinedField,
            r#"
                ---@param p Enum
                function func(p)
                    local x1 = p
                    local x2 = x1
                    local x3 = x2.a
                end
        "#
        ));
    }

    #[test]
    fn test_if_custom_type_1() {
        let mut ws = VirtualWorkspace::new();
        ws.def(
            r#"
                ---@enum Flags
                Flags = {
                    b = 1
                }
            "#,
        );
        assert!(!ws.has_no_diagnostic(
            DiagnosticCode::UndefinedField,
            r#"

                if Flags.a then
                end
        "#
        ));

        assert!(!ws.has_no_diagnostic(
            DiagnosticCode::UndefinedField,
            r#"

                if Flags['a'] then
                end
        "#
        ));
    }

    #[test]
    fn test_if_custom_type_2() {
        let mut ws = VirtualWorkspace::new();
        ws.def(
            r#"
                ---@class Flags
                ---@field a number
                Flags = {}
            "#,
        );

        assert!(!ws.has_no_diagnostic(
            DiagnosticCode::UndefinedField,
            r#"
                if Flags.b then
                end
        "#
        ));

        assert!(ws.has_no_diagnostic(
            DiagnosticCode::UndefinedField,
            r#"
                if Flags["b"] then
                end
        "#
        ));

        assert!(ws.has_no_diagnostic(
            DiagnosticCode::UndefinedField,
            r#"
                ---@type string
                local a
                if Flags[a] then
                end
        "#
        ));

        assert!(ws.has_no_diagnostic(
            DiagnosticCode::UndefinedField,
            r#"
                ---@type string
                local c
                if Flags[c] then
                end
        "#
        ));
    }

    /// A module function annotated in its own file and re-assigned from another file (a test mock)
    /// types a callback's params by its annotation, whichever file was loaded first: the load order
    /// is directory order, so it differs between machines (guh.nvim `util.system` and its spec).
    #[test]
    fn test_callback_param_typed_by_the_annotated_member_in_any_file_order() {
        let util = r#"
            ---@class Res
            ---@field ok boolean

            local M = {}

            ---@param cb fun(r: Res)
            function M.system(cb) end

            return M
        "#;
        let spec = r#"
            local util = require('m.util')
            util.system = function(cb) end
        "#;
        let main = r#"
            local util = require('m.util')
            util.system(function(r)
              local _ = r.code
            end)
        "#;
        for spec_first in [false, true] {
            let mut ws = VirtualWorkspace::new();
            // One batch, as `emmylua_check` loads a workspace: file ids follow the batch's order.
            ws.def_files(if spec_first {
                vec![("test/spec.lua", spec), ("m/util.lua", util)]
            } else {
                vec![("m/util.lua", util), ("test/spec.lua", spec)]
            });
            assert!(
                !ws.has_no_diagnostic(DiagnosticCode::UndefinedField, main),
                "spec_first={spec_first}: `r.code` on `r: Res` is not reported"
            );
        }
    }

    #[test]
    fn test_export() {
        let mut ws = VirtualWorkspace::new();
        ws.def_file(
            "a.lua",
            r#"
            local export = {}

            return export
            "#,
        );
        assert!(!ws.has_no_diagnostic(
            DiagnosticCode::UndefinedField,
            r#"
            local a = require("a")
            a.func()
            "#,
        ));

        assert!(!ws.has_no_diagnostic(
            DiagnosticCode::UndefinedField,
            r#"
            local a = require("a").ABC
            "#,
        ));

        assert!(!ws.has_no_diagnostic(
            DiagnosticCode::UndefinedField,
            r#"
            local export = {}

            export.aaa()

            return export

            "#,
        ));
    }

    #[test]
    fn test_keyof_type() {
        let mut ws = VirtualWorkspace::new();
        ws.def(
            r#"
        ---@class SuiteHooks
        ---@field beforeAll string

        ---@type SuiteHooks
        hooks = {}

        ---@type keyof SuiteHooks
        name = "beforeAll"
            "#,
        );
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::UndefinedField,
            r#"
        local a = hooks[name]
        "#
        ));
    }

    #[test]
    fn test_issue_1018() {
        let mut ws = VirtualWorkspace::new();
        ws.def(
            r#"
            ---@alias TypeGuard<T> boolean

            ---@class MyClass
            ---@class MyInheritedClass : MyClass
            ---@field test fun(): void

            ---@param instance MyClass
            ---@return TypeGuard<MyInheritedClass>
            function typeguard(instance)
                return true
            end


            "#,
        );
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::UndefinedField,
            r#"
            ---@type MyClass
            local instance = {}
            if typeguard(instance) then
                instance:test()
            end
        "#
        ));
    }

    #[test]
    fn test_intersection_array_index_access() {
        let mut ws = VirtualWorkspace::new_with_init_std_lib();

        // Accessing [1] on an intersection type containing an array should not report undefined-field
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::UndefinedField,
            r#"
            function test(...)
                local values = table.pack(...)
                local e = values[1]
            end
            "#
        ));

        // Explicit intersection type annotation
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::UndefinedField,
            r#"
            ---@type integer[] & { n: integer }
            local values
            local e = values[1]
            "#
        ));
    }

    #[test]
    fn test_array_index_with_integer_literal_union() {
        let mut ws = VirtualWorkspace::new();
        let code = r#"
            ---@alias IntegerPartIndex
            ---| 1
            ---| 2

            ---@alias NumericPartIndex
            ---| 1
            ---| number

            local parts --- @type string[]
            local id --- @type 1|2
            local alias_id --- @type IntegerPartIndex
            local numeric_id --- @type NumericPartIndex
            result = parts[id]
            alias_result = parts[alias_id]
            numeric_result = parts[numeric_id]
            "#;

        assert!(ws.has_no_diagnostic(DiagnosticCode::UndefinedField, code));
        assert_eq!(ws.expr_ty("result"), ws.ty("string?"));
        assert_eq!(ws.expr_ty("alias_result"), ws.ty("string?"));
        assert_eq!(ws.expr_ty("numeric_result"), ws.ty("string?"));
    }

    #[test]
    fn test_table_generic_value_with_thread_key() {
        let mut ws = VirtualWorkspace::new();
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::UndefinedField,
            r#"
                ---@class Box<T>
                ---@field value T

                ---@class Container
                ---@field items table<thread, Box<unknown>?>
                local Container = {}

                ---@param co thread
                function Container:get(co)
                    local item = self.items[co]
                    return item
                end
            "#
        ));
    }

    #[test]
    fn test_table_generic_value_with_boolean_key() {
        let mut ws = VirtualWorkspace::new();
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::UndefinedField,
            r#"
                ---@class Box<T>
                ---@field value T

                ---@class Container
                ---@field items table<boolean, Box<unknown>?>
                local Container = {}

                ---@param key boolean
                function Container:get(key)
                    local item = self.items[key]
                    return item
                end
            "#
        ));
    }

    #[test]
    fn test_alias_member_lookup_class_alias() {
        let mut ws = VirtualWorkspace::new();
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::UndefinedField,
            r#"
                ---@class Foo
                ---@field x number

                ---@alias FooAlias Foo

                ---@type FooAlias
                local foo
                local _ = foo.x
            "#
        ));
    }

    #[test]
    fn test_alias_member_lookup_object_alias() {
        let mut ws = VirtualWorkspace::new();
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::UndefinedField,
            r#"
                ---@alias ObjAlias { x: number }

                ---@type ObjAlias
                local foo
                local _ = foo.x
            "#
        ));
    }

    #[test]
    fn test_alias_member_lookup_reports_missing() {
        let mut ws = VirtualWorkspace::new();
        assert!(!ws.has_no_diagnostic(
            DiagnosticCode::UndefinedField,
            r#"
                ---@class Foo
                ---@field x number

                ---@alias FooAlias Foo

                ---@type FooAlias
                local foo
                local _ = foo.missing
            "#
        ));
    }

    #[test]
    fn test_alias_member_lookup_unknown_any() {
        let mut ws = VirtualWorkspace::new();
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::UndefinedField,
            r#"
                ---@alias Anything unknown

                ---@type Anything
                local a
                local _ = a.foo
            "#
        ));
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::UndefinedField,
            r#"
                ---@alias Anything any

                ---@type Anything
                local a
                local _ = a.foo
            "#
        ));
    }

    #[test]
    fn test_alias_member_lookup_generic_alias() {
        let mut ws = VirtualWorkspace::new();
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::UndefinedField,
            r#"
                ---@class Box
                ---@field value string

                ---@alias GenericBox<T> Box

                ---@type GenericBox<number>
                local box
                local _ = box.value
            "#
        ));
    }

    #[test]
    fn test_alias_member_lookup_cross_file() {
        let mut ws = VirtualWorkspace::new();
        ws.def_file(
            "types.lua",
            "---@class Foo
---@field x number
---@alias FooAlias Foo",
        );
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::UndefinedField,
            r#"
                ---@type FooAlias
                local foo
                local _ = foo.x
            "#
        ));
    }

    #[test]
    fn test_global_runtime_class_members_cross_file() {
        let mut ws = VirtualWorkspace::new();
        ws.def_file(
            "player_api.lua",
            "---@meta
---@class _KLuaPlayer
_KLuaPlayer = {}
---@param szMsg string
function _KLuaPlayer.Msg(szMsg) end",
        );
        ws.def_file("alias.lua", "---@alias KLuaPlayer _KLuaPlayer");
        ws.def_file(
            "kplayer.lua",
            "---@class KPlayer
KPlayer = {}
---@return KLuaPlayer
function KPlayer.GetPlayerObjById() end",
        );
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::UndefinedField,
            r#"
                local pPlayer = KPlayer.GetPlayerObjById()
                pPlayer.Msg("hello")
            "#
        ));
    }

    #[test]
    fn test_object_index_signature_allows_matching_keys() {
        for (decl, read, accepted) in [
            ("{ [string]: integer }", "pt.X", true),
            ("{ [string]: integer }", "pt['X']", true),
            ("{ [integer]: string }", "pt[1]", true),
            ("{ x: number, [string]: integer }", "pt.y", true),
            // The key must fit the index domain.
            ("{ [integer]: string }", "pt.X", false),
            ("{ x: number, [integer]: string }", "pt.y", false),
        ] {
            let source = format!(
                r#"
                ---@type {decl}
                local pt
                local _ = {read}
                "#
            );
            let mut ws = VirtualWorkspace::new();
            assert_eq!(
                ws.has_no_diagnostic(DiagnosticCode::UndefinedField, &source),
                accepted,
                "{source}"
            );
        }
    }

    /// A definition target is only the assigned member itself: in `x.missing.y = 1` the prefix
    /// `x.missing` is a read (it errors at runtime when absent), so it is reported.
    #[test]
    fn test_prefix_of_an_assignment_target_is_a_read() {
        let mut ws = VirtualWorkspace::new();
        let prefix = r#"
            ---@class Cfg
            ---@field known { y: integer }
            ---@type Cfg
            local x
        "#;
        check::test::assert_clean_cases(
            DiagnosticCode::UndefinedField,
            prefix,
            &[
                ("x.missing.y = 1", false),
                ("function x.missing.f() end", false),
                ("x.known.y = 1", true),
            ],
        );
        // The target itself is a definition, never an access.
        assert!(ws.has_no_diagnostic(
            DiagnosticCode::UndefinedField,
            &format!("{prefix}\nfunction x.known.f() end"),
        ));
    }
}

#[googletest::gtest]
fn enum_runtime_cross_file_global_members() {
    use crate::{DiagnosticCode, VirtualWorkspace};
    use googletest::prelude::*;
    let mut ws = VirtualWorkspace::new();
    ws.def_file(
        "constants.lua",
        r#"
        ---@enum transport.DistanceResult
        DISTANCE_RESULT = { AVAILABLE = 0, UNREACHABLE = -2 }
    "#,
    );
    assert_that!(
        ws.has_no_diagnostic(
            DiagnosticCode::UndefinedField,
            r#"
        local a = DISTANCE_RESULT.UNREACHABLE
        local b = DISTANCE_RESULT['AVAILABLE']
        return a, b
    "#
        ),
        eq(true)
    );
    assert_that!(
        ws.has_no_diagnostic(
            DiagnosticCode::UndefinedField,
            "return DISTANCE_RESULT.TYPO"
        ),
        eq(false)
    );
}

#[googletest::gtest]
fn enum_runtime_cross_file_values_are_not_runtime_tables() {
    use crate::{DiagnosticCode, VirtualWorkspace};
    use googletest::prelude::*;
    let mut ws = VirtualWorkspace::new();
    ws.def_file(
        "constants.lua",
        r#"
        ---@enum transport.DistanceResult
        DISTANCE_RESULT = { AVAILABLE = 0, UNREACHABLE = -2 }
        ---@type transport.DistanceResult
        CURRENT_DISTANCE = DISTANCE_RESULT.AVAILABLE
    "#,
    );
    for source in [
        "return CURRENT_DISTANCE.UNREACHABLE",
        "---@param result transport.DistanceResult\nlocal function f(result) return result.UNREACHABLE end",
        "---@type transport.DistanceResult\nlocal DISTANCE_RESULT = 0\nreturn DISTANCE_RESULT.UNREACHABLE",
    ] {
        assert_that!(
            ws.has_no_diagnostic(DiagnosticCode::UndefinedField, source),
            eq(false),
            "{source}"
        );
    }
}

#[googletest::gtest]
fn enum_runtime_same_file_local_members() {
    use crate::{DiagnosticCode, VirtualWorkspace};
    use googletest::prelude::*;
    for name in ["LocalEnum", "Alias"] {
        let mut ws = VirtualWorkspace::new();
        let declaration =
            format!("---@enum LocalEnum\nlocal {name} = {{READY = 1, STOPPED = -2}}\n");
        assert_that!(
            ws.has_no_diagnostic(
                DiagnosticCode::UndefinedField,
                &format!(
                    "{declaration} local a = {name}.READY\nif {name}['STOPPED'] then return a end"
                )
            ),
            eq(true),
            "{name}"
        );
        assert_that!(
            ws.has_no_diagnostic(
                DiagnosticCode::UndefinedField,
                &format!("{declaration} if {name}['TYPO'] then return end")
            ),
            eq(false),
            "{name}"
        );
    }
}

#[googletest::gtest]
fn array_append_after_unrelated_declarations() {
    use crate::{DiagnosticCode, VirtualWorkspace};
    use googletest::prelude::*;
    let sources = [
        // No declaration at all: the baseline must stay clean.
        r#"
        local info = {}
        info[#info + 1] = ''
    "#,
        // A class declared earlier must not leak onto later table literals.
        r#"
        ---@class SomeClass
        ---@field name string
        local SomeClass = {}
        local function new() return SomeClass end

        local info = {}
        info[#info + 1] = ''
    "#,
        // An alias declared earlier must not leak either.
        r#"
        ---@alias NameList string[]
        local function names() return {} end

        local info = {}
        info[#info + 1] = ''
    "#,
        // The reported real-world shape: alias declared right above an unrelated table.
        r#"
        ---@alias Hint string
        local Hints = {}

        local info = {}
        info[#info + 1] = ''
        local _ = info[#info]
    "#,
    ];
    for source in sources {
        let mut ws = VirtualWorkspace::new();
        assert_that!(
            ws.has_no_diagnostic(DiagnosticCode::UndefinedField, source),
            eq(true),
            "{source}"
        );
    }
}

#[googletest::gtest]
fn class_binds_by_doc_comment_ownership_not_name() {
    use crate::{DiagnosticCode, VirtualWorkspace};
    use googletest::prelude::*;
    let mut ws = VirtualWorkspace::new();
    assert_that!(
        ws.has_no_diagnostic(
            DiagnosticCode::UndefinedField,
            r#"
        ---@class Item
        ---@field a number
        local unit = {}
        local _ = unit.typo
    "#
        ),
        eq(false)
    );
    let mut ws = VirtualWorkspace::new();
    assert_that!(
        ws.has_no_diagnostic(
            DiagnosticCode::UndefinedField,
            r#"
        ---@class Item
        ---@field a number
        local unit = {}
        local _ = unit.a
    "#
        ),
        eq(true)
    );
}

#[googletest::gtest]
fn enum_runtime_cross_file_dynamic_and_conditional_keys() {
    use crate::{DiagnosticCode, VirtualWorkspace};
    use googletest::prelude::*;
    let mut ws = VirtualWorkspace::new();
    ws.def_file("constants.lua", "---@enum Status\nSTATUS = { READY = 1 }");
    assert_that!(
        ws.has_no_diagnostic(
            DiagnosticCode::UndefinedField,
            r#"
        ---@param key string
        local function get(key) return STATUS[key] end
        if STATUS['READY'] then return get('READY') end
    "#
        ),
        eq(true)
    );
    assert_that!(
        ws.has_no_diagnostic(
            DiagnosticCode::UndefinedField,
            "if STATUS['TYPO'] then return end"
        ),
        eq(false)
    );
}

#[googletest::gtest]
fn required_module_class_declared_field_is_defined() {
    use crate::{DiagnosticCode, VirtualWorkspace};
    use googletest::prelude::*;
    let mut ws = VirtualWorkspace::new();
    ws.def_file(
        "store.lua",
        "---@class store\n---@field kv string\nlocal M = {}\nreturn M\n",
    );
    assert_that!(
        ws.has_no_diagnostic(
            DiagnosticCode::UndefinedField,
            "local store = require 'store'\nreturn store.kv"
        ),
        eq(true)
    );
    assert_that!(
        ws.has_no_diagnostic(
            DiagnosticCode::UndefinedField,
            "local store = require 'store'\nreturn store.typo"
        ),
        eq(false)
    );
}

#[googletest::gtest]
fn required_module_class_declared_field_is_not_an_injection() {
    use crate::{DiagnosticCode, VirtualWorkspace};
    use googletest::prelude::*;
    let mut ws = VirtualWorkspace::new();
    ws.def_file(
        "store.lua",
        "---@class store\n---@field kv string\nlocal M = {}\nreturn M\n",
    );
    assert_that!(
        ws.has_no_diagnostic(
            DiagnosticCode::InjectField,
            "local store = require 'store'\nstore.kv = 'x'"
        ),
        eq(true)
    );
    assert_that!(
        ws.has_no_diagnostic(
            DiagnosticCode::InjectField,
            "local store = require 'store'\nstore.typo = 'x'"
        ),
        eq(false)
    );
}

/// A call-result prefix (`C.new().x`, `Point(4, 6).x`) has no member path, so the member
/// cannot resolve by owner; the field is still checked against the call's return type.
#[googletest::gtest]
fn call_result_prefix_is_checked_by_type() {
    use crate::{DiagnosticCode, VirtualWorkspace};
    use googletest::prelude::*;
    let mut ws = VirtualWorkspace::new();
    let point = r#"
        ---@class callres.Point
        ---@field x integer
        local Point = {}

        ---@return callres.Point
        function Point.new()
            local p = setmetatable({}, { __index = Point })
            p.x = 1
            return p
        end

        ---@return integer
        function Point:len() return self.x end

        ---@overload fun(x: integer): callres.Point
        local P = setmetatable({}, { __call = function(_, x) return Point.new() end })
    "#;
    assert_that!(
        ws.has_no_diagnostic(
            DiagnosticCode::UndefinedField,
            &format!("{point}\nreturn Point.new().sum"),
        ),
        eq(false)
    );
    assert_that!(
        ws.has_no_diagnostic(
            DiagnosticCode::UndefinedField,
            &format!("{point}\nreturn P(4).sum"),
        ),
        eq(false)
    );
    assert_that!(
        ws.has_no_diagnostic(
            DiagnosticCode::UndefinedField,
            &format!("{point}\nreturn Point.new().x, Point.new():len(), Point.new().len, P(4).x"),
        ),
        eq(true)
    );
}

/// A `---@class` global table whose members are `function lib.f()` (the std `bit` shape):
/// a value of that class reaches the members through the global, from any file.
#[googletest::gtest]
fn class_global_table_members_via_a_value() {
    use crate::{DiagnosticCode, VirtualWorkspace};
    use googletest::prelude::*;
    let mut ws = VirtualWorkspace::new();
    let lib = r#"
        ---@class globlib
        globlib = {}

        ---@return integer
        function globlib.f() return 1 end
    "#;
    let use_it = "local a = globlib\nlocal b = rawget(_G, 'globlib')\nreturn a.f, b.f";
    assert_that!(
        ws.has_no_diagnostic(DiagnosticCode::UndefinedField, &format!("{lib}\n{use_it}")),
        eq(true)
    );
    ws.def_file("globlib.lua", lib);
    assert_that!(
        ws.has_no_diagnostic(DiagnosticCode::UndefinedField, use_it),
        eq(true)
    );
    assert_that!(
        ws.has_no_diagnostic(
            DiagnosticCode::UndefinedField,
            "local a = globlib\nreturn a.typo"
        ),
        eq(false)
    );
    // Assigned in another file: an injection on the global, not the class surface.
    ws.def_file("inject.lua", "globlib.extra = 1");
    assert_that!(
        ws.has_no_diagnostic(
            DiagnosticCode::UndefinedField,
            "local a = globlib\nreturn a.extra"
        ),
        eq(false)
    );
    // The member types as declared, so `a.f()` is not a call of a possibly-nil field.
    ws.def("local a = globlib\nR = a.f()");
    assert_that!(ws.expr_ty("R"), eq(&ws.ty("integer")));
}

/// #82: an enum value keys a `table<K,V>` or `V[]` whose `K` its values fit, as it fits a
/// param of type `K` (an integer enum is an `integer`, a `(key)` enum a `string`).
#[googletest::gtest]
fn enum_value_keys_a_table_of_its_base_type() {
    use crate::{DiagnosticCode, VirtualWorkspace};
    use googletest::prelude::*;
    let mut ws = VirtualWorkspace::new();
    let decls = r#"
        ---@enum ek.E
        local E = { A = 0, B = 1 }
        ---@enum (key) ek.K
        local K = { P = 1, Q = 2 }
        ---@type table<integer, string>
        local ints = {}
        ---@type table<number, string>
        local nums = {}
        ---@type table<string, integer>
        local strs = {}
        ---@type string[]
        local arr = {}
        ---@type table<string,integer> | table<integer,string>
        local both = {}
        ---@type ek.E
        local e
        ---@type ek.K
        local k
    "#;
    for read in ["ints[e]", "nums[e]", "strs[k]", "arr[e]", "both[e]"] {
        expect_that!(
            ws.has_no_diagnostic(
                DiagnosticCode::UndefinedField,
                &format!("{decls}\nreturn {read}")
            ),
            eq(true),
            "{read}"
        );
    }
}

/// #82's guard: an enum whose values do not fit the table's key is still reported.
#[googletest::gtest]
fn enum_value_of_another_base_type_is_still_an_undefined_key() {
    use crate::{DiagnosticCode, VirtualWorkspace};
    use googletest::prelude::*;
    let mut ws = VirtualWorkspace::new();
    let decls = r#"
        ---@enum ek2.E
        local E = { A = 0, B = 1 }
        ---@enum ek2.S
        local S = { X = 'x', Y = 'y' }
        ---@enum ek2.M
        local M = { A = 0, B = 'b' }
        ---@type table<integer, string>
        local ints = {}
        ---@type table<string, integer>
        local strs = {}
        ---@type string[]
        local arr = {}
        ---@type ek2.E
        local e
        ---@type ek2.S
        local s
        ---@type ek2.M
        local m
    "#;
    for read in ["ints[s]", "strs[e]", "arr[s]", "ints[m]"] {
        expect_that!(
            ws.has_no_diagnostic(
                DiagnosticCode::UndefinedField,
                &format!("{decls}\nreturn {read}")
            ),
            eq(false),
            "{read}"
        );
    }
}

/// A class whose base is `string` keys a `table<string,V>` the way `test_super_integer`'s
/// `---@class NewKey: integer` keys a `table<integer,V>`: through its base, transitively.
#[googletest::gtest]
fn named_key_keys_a_table_of_its_base_type() {
    use crate::{DiagnosticCode, VirtualWorkspace};
    use googletest::prelude::*;
    let mut ws = VirtualWorkspace::new();
    let decls = r#"
        ---@class nk.Name: string
        ---@class nk.SubName: nk.Name
        ---@class nk.Id: integer
        ---@type table<string, integer>
        local strs = {}
        ---@type table<integer, string>
        local ints = {}
        ---@type string[]
        local arr = {}
        ---@type nk.Name
        local n
        ---@type nk.SubName
        local sn
        ---@type nk.Id
        local i
    "#;
    for read in ["strs[n]", "strs[sn]", "ints[i]", "arr[i]"] {
        expect_that!(
            ws.has_no_diagnostic(
                DiagnosticCode::UndefinedField,
                &format!("{decls}\nreturn {read}")
            ),
            eq(true),
            "{read}"
        );
    }
}

/// The named-key guard: a class whose base does not fit the table's key is still reported.
#[googletest::gtest]
fn named_key_of_another_base_type_is_still_an_undefined_key() {
    use crate::{DiagnosticCode, VirtualWorkspace};
    use googletest::prelude::*;
    let mut ws = VirtualWorkspace::new();
    let decls = r#"
        ---@class nk2.Name: string
        ---@class nk2.Id: integer
        ---@class nk2.Plain
        ---@type table<string, integer>
        local strs = {}
        ---@type table<integer, string>
        local ints = {}
        ---@type string[]
        local arr = {}
        ---@type nk2.Name
        local n
        ---@type nk2.Id
        local i
        ---@type nk2.Plain
        local p
    "#;
    for read in ["ints[n]", "arr[n]", "strs[i]", "strs[p]", "ints[p]"] {
        expect_that!(
            ws.has_no_diagnostic(
                DiagnosticCode::UndefinedField,
                &format!("{decls}\nreturn {read}")
            ),
            eq(false),
            "{read}"
        );
    }
}

#[cfg(test)]
mod table_field_param_docs {
    use crate::{DiagnosticCode, VirtualWorkspace};
    use googletest::prelude::*;

    const OPTS: &str = "---@class Opts\n---@field name string\n";

    /// Every table position a doc-annotated function field can sit in. `%BODY%` reads a field of `opts`.
    const SHAPES: [(&str, &str); 5] = [
        (
            "local value",
            "local t = {\n---@param opts Opts\nf = function(opts) %BODY% end,\n}",
        ),
        (
            "global value",
            "T = {\n---@param opts Opts\nf = function(opts) %BODY% end,\n}",
        ),
        (
            "nested table",
            "local t = {\n{\n---@param opts Opts\nf = function(opts) %BODY% end,\n},\n}",
        ),
        (
            "call argument",
            "print({\n---@param opts Opts\nf = function(opts) %BODY% end,\n})",
        ),
        (
            "return value",
            "return {\n---@param opts Opts\nf = function(opts) %BODY% end,\n}",
        ),
    ];

    fn undefined_field_in(source: &str) -> bool {
        let mut ws = VirtualWorkspace::new();
        ws.def(OPTS);
        !ws.has_no_diagnostic(DiagnosticCode::UndefinedField, source)
    }

    #[gtest]
    fn param_type_reaches_the_body_in_every_table_position() {
        for (shape, source) in SHAPES {
            let wrong = source.replace("%BODY%", "local _ = opts.nope");
            let right = source.replace("%BODY%", "local _ = opts.name");
            expect_that!(undefined_field_in(&wrong), eq(true), "{shape}: wrong field");
            expect_that!(
                undefined_field_in(&right),
                eq(false),
                "{shape}: right field"
            );
        }
    }

    #[gtest]
    fn each_sibling_field_uses_its_own_docs() {
        let source = |first: &str, second: &str| {
            format!(
                "return {{
                    ---@param a Opts
                    f = function(a) local _ = a.{first} end,
                    ---@param b Opts
                    g = function(b) local _ = b.{second} end,
                }}"
            )
        };
        expect_that!(undefined_field_in(&source("nope", "name")), eq(true));
        expect_that!(undefined_field_in(&source("name", "nope")), eq(true));
        expect_that!(undefined_field_in(&source("name", "name")), eq(false));
    }

    #[gtest]
    fn return_type_is_still_inferred_without_a_return_tag() {
        for (shape, def, call) in [
            (
                "direct",
                "local t = {\n---@param a integer\nf = function(a) return a end,\n}",
                "t.f(1)",
            ),
            (
                "nested",
                "local t = {\n{\n---@param a integer\nf = function(a) return a end,\n},\n}",
                "t[1].f(1)",
            ),
        ] {
            let mut ws = VirtualWorkspace::new();
            ws.def(&format!("{def}\nR = {call}"));
            let actual = ws.expr_ty("R");
            let expected = ws.ty("integer");
            expect_that!(actual, eq(&expected), "{shape}");
        }
    }

    #[gtest]
    fn return_tag_on_a_nested_field_is_read() {
        let mut ws = VirtualWorkspace::new();
        ws.def("local t = {\n{\n---@return string\nf = function() end,\n},\n}\nR = t[1].f()");
        let actual = ws.expr_ty("R");
        let expected = ws.ty("string");
        expect_that!(actual, eq(&expected));
    }

    /// A field that doesn't hold the closure directly must not hand its docs to one.
    #[gtest]
    fn docs_stay_on_the_field_when_the_closure_is_wrapped() {
        let source = "local function wrap(f) return f end
            return {
                ---@param opts Opts
                f = wrap(function(opts) local _ = opts.nope end),
            }";
        expect_that!(undefined_field_in(source), eq(false));
    }

    /// Docs on the statement holding the table describe the statement, not this closure.
    #[gtest]
    fn field_docs_beat_statement_docs() {
        let source = |field: &str| {
            format!(
                "---@param opts string
                local t = {{
                    ---@param opts Opts
                    f = function(opts) local _ = opts.{field} end,
                }}"
            )
        };
        expect_that!(undefined_field_in(&source("nope")), eq(true));
        expect_that!(undefined_field_in(&source("name")), eq(false));
    }

    /// Same as a trailing tag after any statement: the closure is already collected by then.
    #[gtest]
    fn trailing_tag_does_not_type_the_closure() {
        let mut ws = VirtualWorkspace::new();
        expect_that!(
            ws.has_no_diagnostic(
                DiagnosticCode::ParamTypeMismatch,
                "local t = {\nf = function(a) end, ---@param a string\n}\nt.f(1)",
            ),
            eq(true)
        );
    }
}

/// `self.count` in a method of an undeclared class, where only the constructor sets `count`. `self` is typed as the
/// class table, which has no such member, so the read was undefined (in a table the module returns) or nil.
#[test]
fn test_self_reads_a_field_the_constructor_sets() {
    use crate::{DiagnosticCode, VirtualWorkspace};
    let mut ws = VirtualWorkspace::new_with_init_std_lib();
    let mut wrong = Vec::new();
    let reported = |ws: &mut VirtualWorkspace, source: &str| {
        [
            DiagnosticCode::UndefinedField,
            DiagnosticCode::NeedCheckNil,
            DiagnosticCode::ParamTypeMismatch,
            DiagnosticCode::UnnecessaryIf,
        ]
        .into_iter()
        .any(|code| !ws.has_no_diagnostic(code, source))
    };
    let constructors = [
        "function A:new(cb)\n  return setmetatable({ count = 1, cb = cb, info = { x = 1 }, id = nil }, self)\nend",
        "function A.new(cb)\n  return setmetatable({ count = 1, cb = cb, info = { x = 1 }, id = nil }, A)\nend",
        "function A.new(cb)\n  return setmetatable({ count = 1, cb = cb, info = { x = 1 }, id = nil }, { __index = A })\nend",
        "function A.new(cb)\n  local self = setmetatable({}, A)\n  self.count = 1\n  self.cb = cb\n\
         \x20 self.info = { x = 1 }\n  self.id = nil\n  return self\nend",
        "function A:new(cb)\n  local obj = {}\n  obj.count = 1\n  obj.cb = cb\n  obj.info = { x = 1 }\n\
         \x20 obj.id = nil\n  setmetatable(obj, self)\n  return obj\nend",
        "function A:new(opts)\n  opts.count = 1\n  opts.cb = print\n  opts.info = { x = 1 }\n  opts.id = nil\n\
         \x20 return setmetatable(opts, self)\nend",
        // The object comes from a method that reads one of the fields.
        "function A:make()\n  local n = self.count\n  return { n = n }\nend\nfunction A:new(cb)\n\
         \x20 local obj = self:make()\n  obj.count = 1\n  obj.cb = cb\n  obj.info = { x = 1 }\n  obj.id = nil\n\
         \x20 return setmetatable(obj, self)\nend",
    ];
    for constructor in constructors {
        for module in ["A", "{ A }"] {
            let source = |body: &str| {
                format!(
                    "local A = {{}}\nA.__index = A\n{constructor}\nfunction A:read()\n  {body}\nend\nreturn {module}"
                )
            };
            for body in [
                "return self.count + 1",
                "return self.cb(1)",
                "return self.info.x",
                "for _, v in pairs(self.info) do print(v) end",
                "if self.id then print(1) end",
                "return function() return self.info.x end",
            ] {
                if reported(&mut ws, &source(body)) {
                    wrong.push(format!("reported:\n{}", source(body)));
                }
            }
            // A name no constructor sets is still missing, read as a value or into. Only the
            // module's own table is a closed surface: a key another literal lacks is unknown.
            for body in ["return self.tpyo.x", "return self.tpyo(1)"] {
                if reported(&mut ws, &source(body)) != (module == "A") {
                    wrong.push(format!("{module} should decide:\n{}", source(body)));
                }
            }
        }
        // The module's own surface is as strict as before: an instance's field is not on the class.
        for body in ["return self.tpyo", "return A.tpyo", "return A.count"] {
            let source = format!(
                "local A = {{}}\nA.__index = A\n{constructor}\nfunction A:read()\n  {body}\nend\nreturn A"
            );
            if ws.has_no_diagnostic(DiagnosticCode::UndefinedField, &source) {
                wrong.push(format!("missing:\n{source}"));
            }
        }
    }
    // The fields of another table's instances say nothing about this one's.
    let source = "local B = {}\nB.__index = B\nfunction B.new() return setmetatable({ count = 1 }, B) end\n\
                  local A = {}\nA.__index = A\nfunction A:read() return self.count, B end\nreturn A";
    if ws.has_no_diagnostic(DiagnosticCode::UndefinedField, source) {
        wrong.push(format!("missing:\n{source}"));
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n---\n"));
}

/// `self` in `function M.f()` is `M`, for a nested write and for its read.
#[test]
fn test_self_of_a_dot_function_reaches_nested_writes() {
    use crate::{DiagnosticCode, VirtualWorkspace};
    let mut ws = VirtualWorkspace::new_with_init_std_lib();
    for (read, valid) in [
        ("self.item.sub", true),
        ("M.item.sub", true),
        ("self.typo", false),
    ] {
        let source = format!(
            "local M = {{}}\nfunction M.set()\n  self.item = {{ value = 1 }}\n  self.item.sub = 2\nend\n\
             function M.get()\n  return {read}\nend\nreturn M"
        );
        assert_eq!(
            ws.has_no_diagnostic(DiagnosticCode::UndefinedField, &source),
            valid,
            "{read}"
        );
    }
}

#[test]
fn enum_table_defined_by_generic_constructor_in_other_file() {
    use crate::{DiagnosticCode, VirtualWorkspace};

    let mut ws = VirtualWorkspace::new();
    ws.def_file(
        "helper.lua",
        r#"---@generic T
---@param input T
---@return T
function identity(input)
end
"#,
    );
    assert!(
        ws.has_no_diagnostic(
            DiagnosticCode::UndefinedField,
            r#"---@enum Kind
local Kind = identity {
    first = 123,
}
local value = Kind.first
"#
        ),
        "enum fields declared in another file must be resolvable"
    );
}

#[test]
fn enum_table_defined_by_generic_constructor_in_same_file() {
    use crate::{DiagnosticCode, VirtualWorkspace};

    let mut ws = VirtualWorkspace::new();
    assert!(
        ws.has_no_diagnostic(
            DiagnosticCode::UndefinedField,
            r#"---@generic T
---@param input T
---@return T
function identity(input)
end
---@enum Kind
local Kind = identity {
    first = 123,
}
local value = Kind.first
"#
        ),
        "enum fields declared in the same file must be resolvable"
    );
}

#[test]
fn global_enum_table_defined_by_generic_constructor_in_other_file() {
    use crate::{DiagnosticCode, VirtualWorkspace};

    let mut ws = VirtualWorkspace::new();
    ws.def_file(
        "constants.lua",
        r#"---@generic T
---@param input T
---@return T
function identity(input)
end
---@enum Kind
Kind = identity {
    first = 1,
}
"#,
    );
    assert!(
        ws.has_no_diagnostic(DiagnosticCode::UndefinedField, "local value = Kind.first\n"),
        "global enum fields declared in another file must be resolvable"
    );
}

#[test]
fn required_table_field_keeps_value_type_in_call_argument() {
    use crate::{DiagnosticCode, VirtualWorkspace};

    let mut ws = VirtualWorkspace::new();
    ws.def_file(
        "module.lua",
        r#"local data = {
    first = 1,
    second = 2,
}
return data
"#,
    );
    assert!(
        ws.has_no_diagnostic(
            DiagnosticCode::ParamTypeMismatch,
            r#"local data = require("module")
---@param a integer
---@param b integer
local function take(a, b)
end
take(data.first, data.second)
"#
        ),
        "module table fields must keep their integer type as call arguments"
    );
}

#[test]
fn class_definition_table_allows_cross_file_field_definition() {
    use crate::{DiagnosticCode, VirtualWorkspace};

    let mut ws = VirtualWorkspace::new();
    ws.def_file(
        "defs.lua",
        r#"---@class Sample
sample = {}
sample.first = 1
"#,
    );
    assert!(
        ws.has_no_diagnostic(DiagnosticCode::InjectField, "sample.second = 2\n"),
        "a class definition table may gain fields from another file"
    );
}

#[test]
fn function_returned_class_reference_rejects_new_field() {
    use crate::{DiagnosticCode, VirtualWorkspace};

    let mut ws = VirtualWorkspace::new();
    assert!(
        !ws.has_no_diagnostic(
            DiagnosticCode::InjectField,
            r#"---@class Sample
---@return Sample
local function make()
end
local value = make()
value.extra = 1
"#
        ),
        "a function-returned class reference must not gain new fields"
    );
}

#[test]
fn inferred_function_return_of_class_table_is_a_reference() {
    use crate::{DiagnosticCode, VirtualWorkspace};

    let mut ws = VirtualWorkspace::new();
    assert!(
        !ws.has_no_diagnostic(
            DiagnosticCode::InjectField,
            r#"---@class Sample
local sample = {}
sample.first = 1
local function make()
    return sample
end
local value = make()
value.extra = 2
"#
        ),
        "returning a class definition table through a function produces a reference"
    );
}

#[test]
fn enum_definition_table_members_resolve_across_files() {
    use crate::{LuaType, VirtualWorkspace};

    for (helper, definition) in [
        ("", "---@enum Choice\nchoice = { first = 13 }\n"),
        (
            "---@generic T\n---@param entries T\n---@return T\nfunction makeEnum(entries) end\n",
            "---@enum Choice\nchoice = makeEnum { first = 13 }\n",
        ),
        (
            "function makeEnum(entries) end\n",
            "---@enum Choice\nchoice = makeEnum { first = 13 }\n",
        ),
    ] {
        let mut ws = VirtualWorkspace::new();
        if !helper.is_empty() {
            ws.def_file("helper.lua", helper);
        }
        ws.def_file("defs.lua", definition);
        let ty = ws.expr_ty("choice.first");
        assert!(
            matches!(ty, LuaType::IntegerConst(13)),
            "enum definition table member must resolve across files: {definition}: {ty:?}"
        );
    }
}

#[test]
fn member_assigned_enum_and_class_definition_fields_resolve() {
    use crate::{LuaType, VirtualWorkspace};

    let mut ws = VirtualWorkspace::new();
    ws.def(
        r#"local registry = {}
---@enum Choice
registry.Choice = {
    first = 13,
}
---@class Entry
registry.Entry = {
    name = "entry",
}
enum_value = registry.Choice.first
class_field = registry.Entry.name
"#,
    );
    assert_eq!(ws.expr_ty("enum_value"), LuaType::IntegerConst(13));
    assert!(matches!(ws.expr_ty("class_field"), LuaType::StringConst(_)));
}

/// An enum's table exported through a module field is the same table in the requiring file,
/// whether the literal is the initializer or a call's argument.
#[test]
fn enum_table_members_resolve_through_a_module_field() {
    use crate::{DiagnosticCode, VirtualWorkspace};

    for initializer in [
        "{ LOCAL = 1, COMMIT = 2 }",
        "enum { LOCAL = 1, COMMIT = 2 }",
    ] {
        let mut ws = VirtualWorkspace::new();
        ws.def_file(
            "rev.lua",
            &format!(
                r#"
---@generic T
---@param t T
---@return T
local function enum(t) return t end
local M = {{}}
---@enum RevType
local RevType = {initializer}
M.RevType = RevType
---@param rev RevType
function M.take(rev) return rev end
return M
"#
            ),
        );
        assert!(
            ws.has_no_diagnostic(
                DiagnosticCode::UndefinedField,
                r#"
local RevType = require('rev').RevType
local rev = require('rev')
local a = RevType.COMMIT
local b = rev.RevType.LOCAL
rev.take(a)
"#
            ),
            "{initializer}"
        );
        // The module that returns the table itself, and one that holds it in a table field.
        ws.def_file(
            "direct.lua",
            &format!("local function enum(t) return t end\n---@enum Direct\nlocal D = {initializer}\nreturn D"),
        );
        ws.def_file(
            "field.lua",
            "local R = require('rev').RevType\nreturn { nested = R }",
        );
        assert!(
            ws.has_no_diagnostic(
                DiagnosticCode::UndefinedField,
                "local a = require('direct').COMMIT\nlocal D = require('direct')\nlocal b = D.LOCAL\nlocal c = require('field').nested.LOCAL",
            ),
            "{initializer}: direct and nested"
        );
        for missing in [
            "local RevType = require('rev').RevType\nlocal a = RevType.STAGE",
            "---@type RevType\nlocal value\nlocal a = value.COMMIT",
        ] {
            assert!(
                !ws.has_no_diagnostic(DiagnosticCode::UndefinedField, missing),
                "{initializer}: {missing}"
            );
        }
    }
}

/// A member its guard proved present is not undefined, though the owner that stays in the branch
/// (an open table, a type with no declaration) does not declare it. The guard itself is reported
/// as before, and so is another member.
#[googletest::gtest]
fn a_guarded_read_of_an_open_owner_is_not_undefined() {
    use crate::DiagnosticCode;
    use crate::check::test::{check_source, count_by_code};
    use googletest::prelude::*;
    let decls = r#"
        ---@class guarded.Item
        ---@field buf? number
        ---@field filename string
        ---@alias guarded.Any guarded.Object|guarded.Any[]|string|integer|boolean|nil
        ---@alias guarded.Object table<string, guarded.Any>
    "#;
    for (body, expected) in [
        // `not o.filename` leaves `{ filename?: string }` alone, which `o.buf` kept.
        (
            "---@param o guarded.Item|{ filename?: string }
            return function(o) if o.buf and not o.filename then print(o.buf) end end",
            0,
        ),
        // The guard on `v.kind` leaves no array, which has no named member.
        (
            "---@param v guarded.Any
            return function(v)
                if type(v) == 'table' and v.kind then print(v.message, v.title) end
            end",
            0,
        ),
        (
            "---@param c guarded.Missing
            return function(c) if c.root then print(c.root) end end",
            1,
        ),
        (
            "---@param c guarded.Missing
            return function(c) return c.q and c.q ~= '' and c.q:upper() or nil end",
            1,
        ),
        (
            "---@param c guarded.Missing
            return function(c) if type(c.n) == 'number' then return c.n end end",
            1,
        ),
        // A computed key is excused inside a condition, so the guarded read is the one to report.
        (
            "---@type { prev: string }[]
            local store = {}
            ---@param name string
            return function(name)
                if store[name] ~= nil then return store[name].prev end
            end",
            1,
        ),
        // Another member, a test that proves no value, and a write after the guard.
        (
            "---@param c guarded.Missing
            return function(c) if c.root then print(c.other) end end",
            2,
        ),
        (
            "---@param c guarded.Missing
            return function(c) if type(c.n) ~= 'number' then return c.n end end",
            2,
        ),
        (
            "---@param c guarded.Missing
            ---@param d guarded.Missing
            return function(c, d) if c.root then c = d print(c.root) end end",
            2,
        ),
        // A guard outside a loop holds in its body, unless the loop writes what it read.
        (
            "---@param c guarded.Missing
            return function(c) if c.root then for i = 1, 3 do print(i, c.root) end end end",
            1,
        ),
        (
            "---@param c guarded.Missing
            return function(c)
                if not c.root then return end
                for i = 1, 3 do
                    for _, v in ipairs({ i }) do
                        if v == 2 then goto continue end
                        print(c.root)
                        ::continue::
                    end
                end
            end",
            1,
        ),
        (
            "---@param c guarded.Missing
            ---@param d guarded.Missing
            return function(c, d)
                if c.root then for i = 1, 3 do print(i, c.root) c = d end end
            end",
            2,
        ),
        (
            "---@param c guarded.Missing
            ---@param d guarded.Missing
            return function(c, d)
                if c.root then
                    for _ = 1, 3 do
                        for i = 1, 3 do print(i, c.root) end
                        c = d
                    end
                end
            end",
            2,
        ),
        // Every kind of loop may run its write before the read.
        (
            "---@param c guarded.Missing
            ---@param d guarded.Missing
            return function(c, d, k) if c.root then while k() do print(c.root) c = d end end end",
            2,
        ),
        (
            "---@param c guarded.Missing
            ---@param d guarded.Missing
            return function(c, d, k) if c.root then repeat print(c.root) c = d until k() end end",
            2,
        ),
        (
            "---@param c guarded.Missing
            ---@param d guarded.Missing
            return function(c, d)
                if c.root then for _ in ipairs({ 1 }) do print(c.root) c = d end end
            end",
            2,
        ),
        // A write in a loop around the guard too, one that ended before it, or one of another
        // function does not come between the guard and the read.
        (
            "---@param c guarded.Missing
            ---@param d guarded.Missing
            return function(c, d)
                while d ~= c do
                    if c.root then for i = 1, 3 do print(i, c.root) end end
                    c = d
                end
            end",
            1,
        ),
        (
            "---@param c guarded.Missing
            ---@param d guarded.Missing
            return function(c, d)
                for _ = 1, 3 do c = d end
                if c.root then for i = 1, 3 do print(i, c.root) end end
            end",
            1,
        ),
        (
            "---@param c guarded.Missing
            ---@param d guarded.Missing
            return function(c, d)
                local function swap() for _ = 1, 3 do c = d end end
                if c.root then for i = 1, 3 do print(i, c.root) end end
                return swap
            end",
            1,
        ),
        // A `break` leaves before the write, which an earlier iteration may have run.
        (
            "---@param c guarded.Missing
            ---@param d guarded.Missing
            return function(c, d)
                if c.root then
                    while true do
                        if d == c then break end
                        c = d
                    end
                    print(c.root)
                end
            end",
            2,
        ),
        (
            "---@param c guarded.Missing
            ---@param d guarded.Missing
            return function(c, d)
                if c.root then
                    while true do
                        if d == c then break end
                        d = c
                    end
                    for i = 1, 3 do print(i, c.root) end
                end
            end",
            1,
        ),
    ] {
        let diags = check_source(&format!("{decls}\n{body}"));
        expect_that!(
            count_by_code(&diags, DiagnosticCode::UndefinedField),
            eq(expected),
            "{body}\n{diags:#?}"
        );
    }
}
