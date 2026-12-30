# Copyright (c) Meta Platforms, Inc. and affiliates.
#
# This source code is licensed under the MIT license found in the
# LICENSE file in the root directory of this source tree.

# format-options: showDocs

import shapes
from shapes import Square

square = Square(2)
square.area()
shapes.unit().side


class Tile(Square):
    def area(self):
        return self.side
