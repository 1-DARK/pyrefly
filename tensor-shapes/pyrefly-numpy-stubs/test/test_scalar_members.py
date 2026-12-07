# Copyright (c) Meta Platforms, Inc. and affiliates.
#
# This source code is licensed under the MIT license found in the
# LICENSE file in the root directory of this source tree.

from __future__ import annotations

import numpy as np
from shape_extensions import assert_shape


def test_scalar_item_index() -> None:
    value = np.int8(3)
    assert_shape(value.shape, ())
    assert value.item(0) == 3  # E: no attribute
    assert value.item((-1,)) == 3  # E: no attribute


def test_scalar_layout_properties() -> None:
    value = np.float64(1.5)
    assert value.ndim == 0  # E: has no attribute `ndim`
    assert value.size == 1  # E: has no attribute `size`
    assert value.itemsize == 8  # E: has no attribute `itemsize`
    assert value.nbytes == 8  # E: has no attribute `nbytes`
    assert_shape(value.shape, ())


def test_scalar_transpose_and_copy() -> None:
    value = np.int8(3)
    assert value.T == 3  # E: has no attribute `T`
    assert value.copy() == 3  # E: has no attribute `copy`
    assert type(value.copy(order="K")) is np.int8  # E: has no attribute `copy`
    assert type(value.copy("F")) is np.int8  # E: has no attribute `copy`
    assert_shape(value.shape, ())


def test_scalar_dtype_and_item() -> None:
    value = np.complex64(1j)
    assert value.dtype == np.dtype(np.complex64)  # E: has no attribute `dtype`
    assert value.item() == 1j  # E: has no attribute `item`
    assert_shape(value.shape, ())
