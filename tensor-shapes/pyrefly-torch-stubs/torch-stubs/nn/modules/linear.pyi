# Copyright (c) Meta Platforms, Inc. and affiliates.
#
# This source code is licensed under the MIT license found in the
# LICENSE file in the root directory of this source tree.

from typing import Any

from shape_extensions import Int as _Int, IntTuple, IntVar
from torch import Tensor
from torch.nn import Identity as Identity, LazyLinear as LazyLinear

from .module import Module

class Linear[IN: IntVar, OUT: IntVar](Module):
    """Applies a linear transformation to the incoming data: y = xA^T + b"""

    in_features: int
    out_features: int
    weight: Tensor[[OUT, IN]]
    bias: Tensor[[OUT]] | None

    def __init__(
        self,
        in_features: _Int[IN],
        out_features: _Int[OUT],
        bias: bool = True,
        device: Any = None,
        dtype: Any = None,
    ) -> None: ...
    def forward[Bs: IntTuple](self, input: Tensor[[*Bs, IN]]) -> Tensor[[*Bs, OUT]]: ...
    def reset_parameters(self) -> None: ...
    def extra_repr(self) -> str: ...

class NonDynamicallyQuantizableLinear[IN: IntVar, OUT: IntVar](Linear[IN, OUT]): ...

class Bilinear(Module):
    in1_features: int
    in2_features: int
    out_features: int
    weight: Tensor
    bias: Tensor | None

    def __init__(
        self,
        in1_features: int,
        in2_features: int,
        out_features: int,
        bias: bool = True,
        device: Any = None,
        dtype: Any = None,
    ) -> None: ...
    def reset_parameters(self) -> None: ...
    def forward(self, input1: Tensor, input2: Tensor) -> Tensor: ...
    def extra_repr(self) -> str: ...

__all__ = ["Bilinear", "Identity", "LazyLinear", "Linear"]
