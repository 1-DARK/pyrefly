# Copyright (c) Meta Platforms, Inc. and affiliates.
#
# This source code is licensed under the MIT license found in the
# LICENSE file in the root directory of this source tree.

from typing import Any

from torch.nn import Module as Module

from . import linear as linear
from .linear import Bilinear as Bilinear, Linear as Linear

def __getattr__(name: str) -> Any: ...
