# Copyright (c) Meta Platforms, Inc. and affiliates.
#
# This source code is licensed under the MIT license found in the
# LICENSE file in the root directory of this source tree.

from __future__ import annotations

import torch
from shape_extensions import assert_shape


def test_linalg_norm_axis_keyword() -> None:
    x = torch.ones(4, 3)
    # E: assert_shape
    # E: Unexpected keyword argument `axis` in function `torch.linalg.norm`
    assert_shape(torch.linalg.norm(x, axis=1).shape, (4,))
