# Copyright (c) Meta Platforms, Inc. and affiliates.
#
# This source code is licensed under the MIT license found in the
# LICENSE file in the root directory of this source tree.

from __future__ import annotations

from typing import TYPE_CHECKING

import torch
from shape_extensions import assert_shape


def test_tensordot_explicit_axes() -> None:
    a = torch.ones(2, 3)
    b = torch.ones(4, 3)
    # E: No matching overload found for function `torch.tensordot`
    via_tuple = torch.tensordot(a, b, ((-1,), (-1,)))
    # E: No matching overload found for function `torch.tensordot`
    via_list = torch.tensordot(a, b, dims=[[-1], [-1]])
    if not TYPE_CHECKING:
        assert_shape(via_tuple.shape, (2, 4))
        assert_shape(via_list.shape, (2, 4))
