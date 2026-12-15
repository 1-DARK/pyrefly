# Copyright (c) Meta Platforms, Inc. and affiliates.
#
# This source code is licensed under the MIT license found in the
# LICENSE file in the root directory of this source tree.

from __future__ import annotations

import torch
from shape_extensions import assert_shape


def test_make_quantized_tensor_preserves_shape() -> None:
    raw = torch.zeros(2, 3, dtype=torch.int8)
    scales = torch.ones(2)
    zero_points = torch.zeros(2, dtype=torch.int64)
    per_channel = torch._make_per_channel_quantized_tensor(raw, scales, zero_points, 0)
    per_tensor = torch._make_per_tensor_quantized_tensor(raw, 1.0, 0)
    assert_shape(per_channel.shape, (2, 3))
    assert_shape(per_tensor.shape, (2, 3))
