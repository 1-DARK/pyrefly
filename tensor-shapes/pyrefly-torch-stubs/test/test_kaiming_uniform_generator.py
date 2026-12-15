# Copyright (c) Meta Platforms, Inc. and affiliates.
#
# This source code is licensed under the MIT license found in the
# LICENSE file in the root directory of this source tree.

from __future__ import annotations

import torch
from shape_extensions import assert_shape
from torch import nn


def test_initialization_generator() -> None:
    x = torch.empty(2, 3)
    generator = torch.Generator().manual_seed(0)
    # E: Unexpected keyword argument `generator`
    assert_shape(nn.init.kaiming_uniform_(x, generator=generator).shape, (2, 3))
