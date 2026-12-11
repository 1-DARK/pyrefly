# Copyright (c) Meta Platforms, Inc. and affiliates.
#
# This source code is licensed under the MIT license found in the
# LICENSE file in the root directory of this source tree.

from __future__ import annotations

from typing import assert_type

import numpy as np
from shape_extensions import assert_shape


def test_structured_dtype_names_and_fields() -> None:
    structured = np.dtype([("x", "f4"), ("y", "f8")])
    assert_type(structured.names, tuple[str, ...] | None)
    assert structured.names == ("x", "y")
    fields = structured.fields
    assert fields is not None
    field_dtype, offset, *_ = fields["y"]
    assert_type(field_dtype, np.dtype)
    assert_type(offset, int)
    assert offset == 4
    assert np.dtype("f8").names is None
    assert np.dtype("f8").fields is None
    assert_shape(np.zeros(2, dtype=structured).shape, (2,))
