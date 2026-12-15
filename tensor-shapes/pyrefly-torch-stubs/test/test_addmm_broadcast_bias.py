# Copyright (c) Meta Platforms, Inc. and affiliates.
#
# This source code is licensed under the MIT license found in the
# LICENSE file in the root directory of this source tree.

from __future__ import annotations

import torch
from shape_extensions import assert_raises, assert_shape


def test_addmm_broadcast_bias() -> None:
    mat1 = torch.ones(2, 4)
    mat2 = torch.ones(4, 3)
    assert_shape(torch.addmm(torch.ones(3), mat1, mat2).shape, (2, 3))
    assert_shape(torch.addmm(torch.ones(1, 3), mat1, mat2).shape, (2, 3))
    with assert_raises(RuntimeError):
        torch.addmm(torch.ones(4), mat1, mat2)  # E: cannot expand the receiver shape
