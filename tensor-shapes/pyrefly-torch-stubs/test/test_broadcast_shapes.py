# Copyright (c) Meta Platforms, Inc. and affiliates.
#
# This source code is licensed under the MIT license found in the
# LICENSE file in the root directory of this source tree.

from __future__ import annotations

from typing import assert_type, TYPE_CHECKING

import torch
from shape_extensions import assert_shape
from torch import Tensor


def test_broadcast_shapes() -> None:
    x = torch.ones(2, 1)
    y = torch.ones(3)
    if not TYPE_CHECKING:
        assert_shape(torch.broadcast_shapes(x.shape, y.shape), (2, 3))


if TYPE_CHECKING:

    def check_broadcast_shapes(x: Tensor, y: Tensor) -> None:
        # E: assert_type
        # E: No attribute `broadcast_shapes` in module `torch`
        assert_type(torch.broadcast_shapes(x.shape, y.shape), torch.Size)
