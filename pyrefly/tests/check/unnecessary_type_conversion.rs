/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use crate::testcase;

testcase!(
    test_str_to_str,
    r#"
def f(x: str) -> None:
    y = str(x)  # E: Unnecessary `str()` call; argument is already of type `str`
"#,
);

testcase!(
    test_int_to_int,
    r#"
def f(x: int) -> None:
    y = int(x)  # E: Unnecessary `int()` call; argument is already of type `int`
"#,
);

testcase!(
    test_float_to_float_ok,
    r#"
def f(x: float) -> None:
    y = float(x)  # OK - `x` may be an int due to numeric tower compatibility.
"#,
);

testcase!(
    test_int_to_str_ok,
    r#"
def f(x: int) -> None:
    y = str(x)  # OK - converting int to str
"#,
);

testcase!(
    test_bool_to_int_ok,
    r#"
def f(x: bool) -> None:
    y = int(x)  # OK - bool is a subtype of int, types are not equal
"#,
);

testcase!(
    test_any_ok,
    r#"
from typing import Any
def f(x: Any) -> None:
    y = str(x)  # OK - argument is Any, type is unknown
"#,
);

testcase!(
    test_bytes_to_bytes,
    r#"
def f(x: bytes) -> None:
    y = bytes(x)  # E: Unnecessary `bytes()` call; argument is already of type `bytes`
"#,
);

testcase!(
    test_bool_to_bool,
    r#"
def f(x: bool) -> None:
    y = bool(x)  # E: Unnecessary `bool()` call; argument is already of type `bool`
"#,
);

testcase!(
    test_bool_to_bool_in_conditional,
    r#"
def f(x: bool) -> None:
    if bool(x):  # E: Unnecessary `bool()` call; argument is already of type `bool`
        pass
"#,
);

testcase!(
    test_type_of_class_ok,
    r#"
def test_str(cls: type[str], x: str) -> str:
    return cls(x)  # OK - `cls` may be a subclass of `str`
def test_int(cls: type[int], x: int) -> int:
    return cls(x)  # OK - `cls` may be a subclass of `int`
def test_bytes(cls: type[bytes], x: bytes) -> bytes:
    return cls(x)  # OK - `cls` may be a subclass of `bytes`
def test_type_var[T: str](cls: type[T], x: str) -> T:
    return cls(x)  # OK - `T` may be a subclass of `str`
"#,
);

// `bool` has no subclasses, so this call does nothing, but only calls that name the class are
// reported.
testcase!(
    test_type_of_bool_ok,
    r#"
def test(cls: type[bool], x: bool) -> bool:
    return cls(x)
"#,
);

testcase!(
    test_explicit_alias_of_class,
    r#"
from typing import TypeAlias
S: TypeAlias = str
def f(x: str) -> None:
    y = S(x)  # E: Unnecessary `str()` call; argument is already of type `str`
"#,
);

testcase!(
    test_one_of_several_callees_ok,
    r#"
def test_loop(x: bytes) -> None:
    for cls in (bytes, bytearray):
        cls(x)  # OK - `cls` can also be `bytearray`
def test_conditional(x: str, flag: bool) -> None:
    convert = str if flag else repr
    convert(x)  # OK - `convert` can also be `repr`
def test_default(x: str, convert=str) -> None:
    convert(x)  # OK - the caller can pass another function
"#,
);

testcase!(
    test_other_name_for_class,
    r#"
Text = str
def test(x: str) -> None:
    convert = str
    convert(x)  # E: Unnecessary `str()` call; argument is already of type `str`
    Text(x)  # E: Unnecessary `str()` call; argument is already of type `str`
"#,
);

testcase!(
    test_literal_bool_ok,
    r#"
from typing import Literal
def f(x: Literal[True]) -> None:
    y = bool(x)  # OK - Literal[True] is not exactly bool
"#,
);

testcase!(
    test_no_args_ok,
    r#"
def f() -> None:
    y = str()  # OK - no argument
"#,
);
