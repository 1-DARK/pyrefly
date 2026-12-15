# Copyright (c) Meta Platforms, Inc. and affiliates.
#
# This source code is licensed under the MIT license found in the
# LICENSE file in the root directory of this source tree.

from __future__ import annotations

import torch
from shape_extensions import assert_shape


def test_fft_axis_keyword() -> None:
    x = torch.ones(4, 3)
    # E: Unexpected keyword argument `axis` in function `torch.fft.fft`
    assert_shape(torch.fft.fft(x, axis=0).shape, (4, 3))
