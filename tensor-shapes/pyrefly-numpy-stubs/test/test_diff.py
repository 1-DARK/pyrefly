# Copyright (c) Meta Platforms, Inc. and affiliates.
#
# This source code is licensed under the MIT license found in the
# LICENSE file in the root directory of this source tree.

from __future__ import annotations

from collections.abc import Sequence
from typing import Any, assert_type

import numpy as np
import numpy.typing as npt
from shape_extensions import assert_raises, assert_shape, IntTuple


def test_diff_default_axis() -> None:
    values = np.arange(4)
    result = np.diff(values)
    assert_type(result, np.ndarray[[3], np.dtype[np.intp]])
    assert_shape(result.shape, (3,))
    assert_shape((result + values[:-1]).shape, (3,))


def test_diff_axis_and_order() -> None:
    values = np.zeros((2, 4))
    assert_shape(np.diff(values, n=2, axis=1).shape, (2, 2))
    assert_shape(np.diff(values, n=1, axis=-2).shape, (1, 4))
    assert_shape(np.diff(values, n=5, axis=0).shape, (0, 4))
    assert_shape(np.diff(np.zeros((0,))).shape, (0,))


def test_diff_zero_order() -> None:
    values = np.arange(3)
    result = np.diff(values, n=0, axis=99, prepend=0.5)
    assert_type(result, np.ndarray[[3], np.dtype[np.intp]])
    assert_shape(result.shape, (3,))
    assert result is values


def test_diff_endpoints_keep_rank() -> None:
    result = np.diff(np.arange(4), prepend=0.5)
    assert_shape(result.shape, (int,), runtime=(4,))
    assert result.dtype == np.dtype(np.float64)
    matrix = np.diff(np.ones((2, 4), dtype=np.int16), prepend=0.5)
    assert_shape(matrix.shape, (int, int), runtime=(2, 4))
    assert matrix.dtype == np.dtype(np.float64)


def test_diff_dynamic_arguments() -> None:
    values = np.ones((2, 4), dtype=np.float32)
    order = int("2")
    axis = int("1")
    assert_shape(np.diff(values, n=order).shape, (2, int), runtime=(2, 2))
    result = np.diff(values, axis=axis)
    assert_type(result.dtype, np.dtype[np.float32])
    assert_shape(result.shape, IntTuple, runtime=(2, 3))


def test_diff_datetimes() -> None:
    values = np.zeros(4, dtype=np.datetime64)
    result = np.diff(values)
    assert_shape(result.shape, (3,))
    assert_type(result.dtype, np.dtype[np.timedelta64])
    assert result.dtype.type is np.timedelta64

    second = np.diff(values, n=2)
    dynamic = np.diff(values, n=int("2"))
    positional = np.diff(values, 3)
    assert_type(second.dtype, np.dtype[np.timedelta64])
    assert_type(dynamic.dtype, np.dtype[np.timedelta64])
    assert_type(positional.dtype, np.dtype[np.timedelta64])
    assert_shape(second.shape, (2,))
    assert_shape(dynamic.shape, (int,), runtime=(2,))
    assert_shape(positional.shape, (1,))
    assert second.dtype.type is dynamic.dtype.type is np.timedelta64


def second_difference(xs: list[int]) -> np.ndarray:
    return np.diff(xs, n=2)


def test_diff_int_sequences() -> None:
    values: list[int] = [1, 3, 7]
    first = np.diff(values)
    second = np.diff(values, n=2)
    dynamic = np.diff(values, n=int("2"))
    unchanged = np.diff(values, n=0)

    assert_type(first, np.ndarray[[int], np.dtype[np.intp]])
    assert_type(second, np.ndarray[[int], np.dtype[np.intp]])
    assert_type(dynamic, np.ndarray[[int], np.dtype[np.intp]])
    assert_type(unchanged, list[int])
    assert_shape(first.shape, (int,), runtime=(2,))
    assert_shape(second.shape, (int,), runtime=(1,))
    assert first.tolist() == [2, 4]
    assert second.tolist() == dynamic.tolist() == [2]
    assert unchanged is values

    tuple_values: tuple[int, ...] = (1, 3, 7)
    sequence: Sequence[int] = range(4)
    from_tuple = np.diff(tuple_values)
    from_sequence = np.diff(sequence)
    assert_type(from_tuple, np.ndarray[[int], np.dtype[np.intp]])
    assert_type(from_sequence, np.ndarray[[int], np.dtype[np.intp]])
    assert_shape(from_tuple.shape, (int,), runtime=(2,))
    assert_shape(from_sequence.shape, (int,), runtime=(3,))


def test_diff_nested_float_list() -> None:
    values: list[list[float]] = [[0.0, 0.5], [1.0, 2.0]]
    matrix = np.diff(values)
    assert_type(matrix, np.ndarray[[int, int], np.dtype[np.float64]])
    assert_shape(matrix.shape, (int, int), runtime=(2, 1))
    assert matrix.dtype == np.dtype(np.float64)


def check_diff_generic_sequence(values: npt.ArrayLike, order: int) -> np.ndarray:
    return np.diff(values, n=order)


def test_diff_numpy_scalars() -> None:
    scalars = [np.float32(1), np.float32(4)]
    result = np.diff(scalars)
    assert_type(result, np.ndarray[IntTuple, np.dtype[np.float32]])
    assert_shape(result.shape, IntTuple, runtime=(1,))
    assert result.dtype == np.dtype(np.float32)


def test_diff_negative_order_or_axis_out_of_bounds() -> None:
    with assert_raises(ValueError):
        np.diff(np.zeros((2, 4)), n=-1)  # E: diff order must be non-negative
    with assert_raises(np.exceptions.AxisError):
        np.diff(np.zeros((2, 4)), axis=2)  # E: diff axis out of bounds


def test_diff_rank_zero_or_ignored_axis() -> None:
    n = int("0")
    matrix = np.zeros((2, 4))
    scalar = np.zeros(())
    assert_shape(np.diff(matrix, n=n, axis=99).shape, (2, 4))
    assert_shape(np.diff(scalar, n=n).shape, ())


def test_diff_index_and_boolean_parameters() -> None:
    values = np.ones((2, 4), dtype=np.float32)
    scalar_axis = np.diff(values, axis=np.int64(0))
    bool_order = np.diff(values, n=True, axis=0)
    assert_type(scalar_axis.dtype, np.dtype[np.float32])
    assert_type(bool_order.dtype, np.dtype[np.float32])
    assert_shape(scalar_axis.shape, (int, int), runtime=(1, 4))
    assert_shape(bool_order.shape, (int, int), runtime=(1, 4))

    datetimes = np.zeros((2, 4), dtype=np.datetime64)
    datetime_axis = np.diff(datetimes, axis=np.int64(0))
    datetime_order = np.diff(datetimes, n=True, axis=0)
    assert_type(datetime_axis.dtype, np.dtype[np.timedelta64])
    assert_type(datetime_order.dtype, np.dtype[np.timedelta64])
    assert_shape(datetime_axis.shape, (int, int), runtime=(1, 4))
    assert_shape(datetime_order.shape, (int, int), runtime=(1, 4))
    assert datetime_axis.dtype.type is datetime_order.dtype.type is np.timedelta64


def check_diff_gradual_rank(
    overlay: np.ndarray[IntTuple, np.dtype[np.float32]],
    ordinary: npt.NDArray[np.float32],
    datetimes: npt.NDArray[np.datetime64],
    shape: tuple[int, ...],
    erased: np.ndarray[tuple[Any, ...], np.dtype[np.int16]],
) -> None:
    assert_type(np.diff(overlay), np.ndarray[IntTuple, np.dtype[np.float32]])
    assert_type(
        np.diff(overlay, axis=np.int64(0)),
        np.ndarray[IntTuple, np.dtype[np.float32]],
    )
    assert_type(np.diff(ordinary), np.ndarray[IntTuple, np.dtype[np.float32]])
    assert_type(np.diff(datetimes, n=2), np.ndarray[IntTuple, np.dtype[np.timedelta64]])
    values = np.zeros(shape, dtype=np.float64)
    assert_type(np.diff(values), np.ndarray[IntTuple, np.dtype[np.float64]])
    assert_type(np.diff(erased), np.ndarray[IntTuple, np.dtype[np.int16]])
