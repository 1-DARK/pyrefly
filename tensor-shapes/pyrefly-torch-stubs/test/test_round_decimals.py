# Copyright (c) Meta Platforms, Inc. and affiliates.
#
# This source code is licensed under the MIT license found in the
# LICENSE file in the root directory of this source tree.

from __future__ import annotations

import torch
from shape_extensions import assert_shape


def test_round_decimals() -> None:
    x = torch.ones(4)
    # E: Unexpected keyword argument `decimals`
    assert_shape(torch.round(x, decimals=2).shape, (4,))
    # E: Unexpected keyword argument `decimals`
    assert_shape(x.round(decimals=2).shape, (4,))
