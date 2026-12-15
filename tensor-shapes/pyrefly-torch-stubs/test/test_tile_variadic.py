# Copyright (c) Meta Platforms, Inc. and affiliates.
#
# This source code is licensed under the MIT license found in the
# LICENSE file in the root directory of this source tree.

from __future__ import annotations

import torch
from shape_extensions import assert_shape


def test_variadic_tensor_tile() -> None:
    x = torch.ones(2, 3)
    # E: assert_shape
    # E: No matching overload found for function `torch.Tensor.tile`
    assert_shape(x.tile(1, 2).shape, (2, 6))
