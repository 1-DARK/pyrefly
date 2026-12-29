# pyrefly: partial

import __upstream__
from collections.abc import Callable
from typing import Any

from typing_extensions import TypeIs

# typeshed returns `TypeIs[Callable[..., object]]`, which makes calling a narrowed value of an
# unknown type return `object` instead of `Any`: https://github.com/pyrefly-org/pyrefly/issues/911
def callable(obj: __upstream__.object, /) -> TypeIs[Callable[..., Any]]:
    """
    Return whether the object is callable (i.e., some kind of function).

    Note that classes are callable, as are instances of classes with a
    __call__() method.
    """
    ...
