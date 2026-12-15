# Copyright (c) Meta Platforms, Inc. and affiliates.
#
# This source code is licensed under the MIT license found in the
# LICENSE file in the root directory of this source tree.

from __future__ import annotations

import torch
from shape_extensions import assert_shape


def test_var_modern_and_legacy_options() -> None:
    x = torch.ones(2, 3)
    # E: Unexpected keyword argument `correction`
    assert_shape(x.var(dim=1, correction=0, keepdim=True).shape, (2, 1))
    # E: Unexpected keyword argument `unbiased`
    assert_shape(x.var(unbiased=False).shape, ())
    # E: assert_shape
    # E: Expected 2 positional arguments
    assert_shape(x.var(1, False, True).shape, (2, 1))
    # E: Unexpected keyword argument `correction`
    assert_shape(torch.var(x, dim=1, correction=0, keepdim=True).shape, (2, 1))
    # E: Unexpected keyword argument `unbiased`
    assert_shape(torch.var(x, unbiased=False).shape, ())
    # E: assert_shape
    # E: Expected 3 positional arguments
    assert_shape(torch.var(x, 1, False, True).shape, (2, 1))
