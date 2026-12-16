# Copyright (c) Meta Platforms, Inc. and affiliates.
#
# This source code is licensed under the MIT license found in the
# LICENSE file in the root directory of this source tree.

# The code after a `with` statement whose manager may suppress runs in the
# states where its body may raise, so a name can keep the function or the
# import that the body replaced after such a point.

from contextlib import suppress


def g() -> None: ...


with suppress(Exception):

    def handler() -> None: ...

    g()
    handler = None  # noqa: F811

with suppress(ImportError):
    from cython import cfunc

    g()
    from cython import cfunc  # noqa: F811

with suppress(ImportError):
    from collections import deque as item

    g()
    item = None


@cfunc
def c_function(x):
    return x
