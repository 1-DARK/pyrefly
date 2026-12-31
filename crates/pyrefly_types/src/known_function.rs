/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! Functions that the type checker recognizes by their qualified name.

use dupe::Dupe;
use pyrefly_python::module_name::ModuleName;
use pyrefly_util::assert_bytes;

macro_rules! known_functions {
    ($($variant:ident => ($($module:literal)|+, $name:literal),)*) => {
        /// A function that the type checker treats specially, identified by the modules that
        /// define it and the name it is defined with at the top level of those modules. An entry
        /// lists more than one module when a library and its backport (`typing` and
        /// `typing_extensions`) or two packages of one library (`attrs` and `attr`) define the
        /// same function.
        ///
        /// Variants are named as `KnownClass` variants are, after the first module of the entry.
        #[derive(Debug, Clone, Copy, Dupe, PartialEq, Eq, Hash, PartialOrd, Ord)]
        #[repr(u8)]
        pub enum KnownFunction {
            $($variant,)*
        }

        // `FuncDefId` keeps one more than the tag in a byte, as `Class` does for `KnownClass`.
        const _: () = assert!(
            [$(KnownFunction::$variant),*].len() < 256,
            "`KnownFunction` is limited to 255 entries"
        );

        impl KnownFunction {
            /// The known function defined at the top level of `module` as `name`, if any.
            pub fn lookup(module: ModuleName, name: &str) -> Option<Self> {
                match (module.as_str(), name) {
                    $(($($module)|+, $name) => Some(Self::$variant),)*
                    _ => None,
                }
            }

            /// The known function whose tag (`self as u8`) is `tag`, if any.
            pub(crate) fn from_tag(tag: u8) -> Option<Self> {
                const ALL: &[KnownFunction] = &[$(KnownFunction::$variant),*];
                ALL.get(tag as usize).copied()
            }
        }
    };
}

// `None` takes a tag value that no entry uses, so this also needs the table to leave one free.
assert_bytes!(Option<KnownFunction>, 1);

known_functions! {
    // builtins
    Abs => ("builtins", "abs"),
    Callable => ("builtins", "callable"),
    ClassMethod => ("builtins", "classmethod"),
    Enumerate => ("builtins", "enumerate"),
    GetAttr => ("builtins", "getattr"),
    IsInstance => ("builtins", "isinstance"),
    IsSubclass => ("builtins", "issubclass"),
    Iter => ("builtins", "iter"),
    Len => ("builtins", "len"),
    Repr => ("builtins", "repr"),

    // Standard library
    AbcAbstractMethod => ("abc", "abstractmethod"),
    ContextlibAsyncContextManager => ("contextlib", "asynccontextmanager"),
    ContextlibContextManager => ("contextlib", "contextmanager"),
    CopyReplace => ("copy", "replace"),
    DataclassesAsdict => ("dataclasses", "asdict"),
    DataclassesDataclass => ("dataclasses", "dataclass"),
    DataclassesField => ("dataclasses", "field"),
    DataclassesReplace => ("dataclasses", "replace"),
    FunctoolsTotalOrdering => ("functools", "total_ordering"),
    FunctoolsUpdateWrapper => ("functools", "update_wrapper"),
    FunctoolsWraps => ("functools", "wraps"),
    InspectUnwrap => ("inspect", "unwrap"),
    TypingAssertType => ("typing" | "typing_extensions", "assert_type"),
    TypingCast => ("typing" | "typing_extensions", "cast"),
    TypingDataclassTransform => ("typing" | "typing_extensions", "dataclass_transform"),
    TypingDisjointBase => ("typing" | "typing_extensions", "disjoint_base"),
    TypingFinal => ("typing" | "typing_extensions", "final"),
    TypingNoTypeCheck => ("typing" | "typing_extensions", "no_type_check"),
    TypingOverload => ("typing" | "typing_extensions", "overload"),
    TypingOverride => ("typing" | "typing_extensions", "override"),
    TypingRevealType => ("typing" | "typing_extensions", "reveal_type"),
    TypingRuntimeCheckable => ("typing" | "typing_extensions", "runtime_checkable"),

    // Third-party libraries
    AttrAttrib => ("attr", "attrib"),
    AttrsAssoc => ("attrs" | "attr", "assoc"),
    AttrsEvolve => ("attrs" | "attr", "evolve"),
    AttrsFields => ("attrs" | "attr", "fields"),
    AttrsFieldsDict => ("attrs" | "attr", "fields_dict"),
    AttrsSettersFrozen => ("attrs.setters" | "attr.setters", "frozen"),
    AttrsSettersPipe => ("attrs.setters" | "attr.setters", "pipe"),
    NumbaJit => ("numba.core.decorators", "jit"),
    NumbaNjit => ("numba.core.decorators", "njit"),
    PydanticNoInitField => ("pydantic._internal._model_construction", "NoInitField"),
    PydanticDataclass => ("pydantic.dataclasses", "dataclass"),
    PydanticField => ("pydantic.fields", "Field"),
    PydanticPrivateAttr => ("pydantic.fields", "PrivateAttr"),
    ShapeExtensionsAssertShape => ("shape_extensions", "assert_shape"),
    ShapeExtensionsDefinesAssertShape => ("shape_extensions", "defines_assert_shape"),
    ShapeExtensionsGufuncBroadcast => ("shape_extensions", "gufunc_broadcast"),
    ShapeExtensionsIndexShape => ("shape_extensions", "index_shape"),
    ShapeExtensionsTypeLookup => ("shape_extensions", "type_lookup"),
    SqlAlchemyMappedColumn => ("sqlalchemy.orm" | "sqlalchemy.orm._orm_constructors", "mapped_column"),
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::Arc;

    use pyrefly_python::module::Module;
    use pyrefly_python::module_path::ModulePath;
    use pyrefly_python::nesting_context::NestingContext;
    use pyrefly_python::qname::QName;
    use pyrefly_python::short_identifier::ShortIdentifier;
    use ruff_python_ast::Identifier;
    use ruff_python_ast::name::Name;
    use ruff_text_size::TextRange;

    use super::*;
    use crate::test_type_env::TestTypeEnv;

    fn module(name: &str) -> Module {
        Module::new(
            ModuleName::from_str(name),
            ModulePath::filesystem(PathBuf::from(format!("{name}.py"))),
            Arc::new(String::new()),
        )
    }

    fn identifier(name: &str) -> Identifier {
        Identifier::new(Name::new(name), TextRange::default())
    }

    #[test]
    fn test_lookup() {
        assert_eq!(
            KnownFunction::lookup(ModuleName::builtins(), "len"),
            Some(KnownFunction::Len)
        );
        assert_eq!(
            KnownFunction::lookup(ModuleName::typing(), "cast"),
            Some(KnownFunction::TypingCast)
        );
        assert_eq!(
            KnownFunction::lookup(ModuleName::from_str("typing_extensions"), "cast"),
            Some(KnownFunction::TypingCast),
            "an entry can list more than one module"
        );
        assert_eq!(
            KnownFunction::lookup(ModuleName::from_str("foo"), "len"),
            None,
            "the name alone does not make a known function"
        );
        assert_eq!(
            KnownFunction::lookup(ModuleName::builtins(), "foo"),
            None,
            "the module alone does not make a known function"
        );
    }

    #[test]
    fn test_top_level_function_is_known() {
        let env = TestTypeEnv::new();
        let qname = QName::new(
            identifier("len"),
            NestingContext::toplevel(),
            module("builtins"),
        );
        let len = env.define_function(qname, None);
        assert_eq!(len.known(), Some(KnownFunction::Len));
        assert!(len.is(KnownFunction::Len));
        assert!(!len.is(KnownFunction::IsInstance));
    }

    #[test]
    fn test_same_name_in_other_module_is_not_known() {
        let env = TestTypeEnv::new();
        let qname = QName::new(identifier("len"), NestingContext::toplevel(), module("foo"));
        let len = env.define_function(qname, None);
        assert_eq!(len.known(), None);
        assert!(!len.is(KnownFunction::Len));
    }

    #[test]
    fn test_nested_function_is_not_known() {
        let env = TestTypeEnv::new();
        let outer = identifier("f");
        let nested =
            NestingContext::function(ShortIdentifier::new(&outer), 0, NestingContext::toplevel());
        let qname = QName::new(identifier("len"), nested, module("builtins"));
        let len = env.define_function(qname, None);
        assert_eq!(
            len.known(),
            None,
            "a function named `len` nested in a function in `builtins` is not `builtins.len`"
        );
    }
}
