# Copyright (c) Meta Platforms, Inc. and affiliates.
#
# This source code is licensed under the MIT license found in the
# LICENSE file in the root directory of this source tree.

from __future__ import annotations

from typing import Any, assert_type, Literal

import numpy as np
from shape_extensions import assert_shape


def test_scalar_item_index() -> None:
    value = np.int8(3)
    assert_shape(value.shape, ())
    assert value.item(0) == 3
    assert value.item((-1,)) == 3


def test_scalar_layout_properties() -> None:
    value = np.float64(1.5)
    assert_type(value.ndim, Literal[0])
    assert_type(value.size, Literal[1])
    assert_type(value.itemsize, int)
    assert_type(value.nbytes, int)
    assert value.ndim == 0
    assert value.size == 1
    assert value.itemsize == 8
    assert value.nbytes == 8
    assert_shape(value.shape, ())


def test_scalar_transpose_and_copy() -> None:
    value = np.int8(3)
    assert_type(value.T, np.int8)
    assert_type(value.copy(), np.int8)
    assert_type(value.copy("F"), np.int8)
    assert int(value.T) == 3
    assert value.copy() == 3
    assert type(value.copy(order="K")) is np.int8
    assert type(value.copy("F")) is np.int8
    assert_shape(value.shape, ())


def test_scalar_dtype_and_item() -> None:
    value = np.complex64(1j)
    assert_type(value.dtype, np.dtype[np.complex64])
    assert_type(value.item(), Any)
    assert value.dtype == np.dtype(np.complex64)
    assert value.item() == 1j
    assert_shape(value.shape, ())
