# Copyright (c) Meta Platforms, Inc. and affiliates.
#
# This source code is licensed under the MIT license found in the
# LICENSE file in the root directory of this source tree.

from __future__ import annotations

from typing import assert_type, TYPE_CHECKING

import torch
from shape_extensions import assert_shape
from torch import nn, Tensor
from torch.nn.modules import Linear as ModulesLinear
from torch.nn.modules.linear import Linear


def test_linear_import_identity_and_shape() -> None:
    assert nn.Linear is ModulesLinear is Linear
    assert nn.modules.linear.Linear is Linear
    x = torch.ones(2, 3)
    assert_shape(Linear(3, 5).forward(x).shape, (2, 5))


if TYPE_CHECKING:

    def check_named_imports_share_type(x: Tensor[[2, 3]]) -> None:
        leaf: Linear = nn.Linear(3, 5)
        assert_type(leaf.forward(x), Tensor[[2, int]])
        assert_type(leaf.in_features, int)
        assert_type(leaf.out_features, int)
        assert_type(leaf.extra_repr(), str)
        assert_type(ModulesLinear(3, 5), nn.Linear[3, 5])
        assert_type(nn.modules.linear.Linear(3, 5), nn.Linear[3, 5])
