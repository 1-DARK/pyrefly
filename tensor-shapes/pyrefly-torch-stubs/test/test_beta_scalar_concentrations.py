# Copyright (c) Meta Platforms, Inc. and affiliates.
#
# This source code is licensed under the MIT license found in the
# LICENSE file in the root directory of this source tree.

from __future__ import annotations

from typing import TYPE_CHECKING

import torch
from shape_extensions import assert_shape


def test_beta_scalar_concentrations() -> None:
    # E: parameter `concentration1`
    # E: parameter `concentration0`
    # E: Unexpected keyword argument `validate_args`
    dist = torch.distributions.Beta(2.0, 3.0, validate_args=True)
    if not TYPE_CHECKING:
        assert_shape(dist.mean.shape, ())
