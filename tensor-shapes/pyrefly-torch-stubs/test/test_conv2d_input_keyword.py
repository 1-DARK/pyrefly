# Copyright (c) Meta Platforms, Inc. and affiliates.
#
# This source code is licensed under the MIT license found in the
# LICENSE file in the root directory of this source tree.

from __future__ import annotations

import torch
from shape_extensions import assert_shape
from torch import nn


def test_conv2d_input_keyword() -> None:
    x = torch.ones(1, 2, 5, 5)
    weight = torch.ones(3, 2, 3, 3)
    # E: assert_shape
    # E: Missing argument `self`
    # E: Unexpected keyword argument `input`
    assert_shape(nn.functional.conv2d(input=x, weight=weight).shape, (1, 3, 3, 3))
