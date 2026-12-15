# Copyright (c) Meta Platforms, Inc. and affiliates.
#
# This source code is licensed under the MIT license found in the
# LICENSE file in the root directory of this source tree.

from __future__ import annotations

import torch
from shape_extensions import assert_shape


def test_hann_window_options() -> None:
    # E: Unexpected keyword argument `layout`
    # E: Unexpected keyword argument `requires_grad`
    window = torch.hann_window(4, layout=torch.strided, requires_grad=True)
    assert window.requires_grad
    assert_shape(window.shape, (4,))
