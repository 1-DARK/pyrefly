# Copyright (c) Meta Platforms, Inc. and affiliates.
#
# This source code is licensed under the MIT license found in the
# LICENSE file in the root directory of this source tree.

from __future__ import annotations

import torch
from shape_extensions import assert_shape
from torch import nn


def test_embedding_scalar_and_higher_rank_indices() -> None:
    embedding = nn.Embedding(5, 3)
    # E: assert_shape
    # E: No matching overload found for function `torch.nn.Embedding.forward`
    assert_shape(embedding.forward(torch.tensor(1)).shape, (3,))
    indices = torch.zeros(1, 2, 4, dtype=torch.long)
    # E: assert_shape
    # E: No matching overload found for function `torch.nn.Embedding.forward`
    assert_shape(embedding.forward(indices).shape, (1, 2, 4, 3))
