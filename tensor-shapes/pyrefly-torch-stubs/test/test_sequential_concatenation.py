# Copyright (c) Meta Platforms, Inc. and affiliates.
#
# This source code is licensed under the MIT license found in the
# LICENSE file in the root directory of this source tree.

from __future__ import annotations

from typing import assert_type, TYPE_CHECKING

import torch
import torch.nn as nn
from shape_extensions import assert_shape, IntTuple
from torch import Tensor


def test_sequential_concatenation() -> None:
    first = nn.Sequential(nn.Linear(3, 4))
    second = nn.Sequential(nn.ReLU(), nn.Linear(4, 5))
    x = torch.ones((2, 3))
    combined = first + second
    assert len(combined) == 3
    assert_shape(combined(x).shape, IntTuple, runtime=(2, 5))
    assert_shape(first(x).shape, (2, 4))


def test_sequential_inplace_concatenation() -> None:
    first = nn.Sequential(nn.Linear(3, 4))
    second = nn.Sequential(nn.ReLU(), nn.Linear(4, 5))
    x = torch.ones((2, 3))
    receiver = first
    receiver += second
    assert_shape(receiver(x).shape, IntTuple, runtime=(2, 5))
    assert receiver is first
    # TODO: BUG: The shape of the mutated container is stale through an alias.
    assert_shape(first(x).shape, (2, 4), runtime=(2, 5))


if TYPE_CHECKING:

    def check_explicit_dunders() -> None:
        first = nn.Sequential(nn.Linear(3, 4))
        second = nn.Sequential(nn.Linear(4, 5))
        x = torch.ones((2, 3))
        assert_shape(first.__add__(other=second)(x).shape, IntTuple)
        assert_shape(nn.Sequential.__iadd__(first, second)(x).shape, IntTuple)

    def check_incompatible_layers() -> None:
        model = nn.Sequential(nn.Linear(3, 4)) + nn.Sequential(nn.Linear(7, 5))
        assert_type(model(torch.ones((2, 3))), Tensor)

    def check_gradual_modules(unknown: nn.Sequential) -> None:
        model = nn.Sequential(nn.Linear(3, 4)) + unknown
        assert_type(model(torch.ones((2, 3))), Tensor)

    def check_concatenation_requires_a_sequential(model: nn.Sequential) -> None:
        model + nn.ReLU()  # E: `+` is not supported
        model += nn.ReLU()  # E: `+=` is not supported
