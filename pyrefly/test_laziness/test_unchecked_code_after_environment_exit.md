# Unchecked code after an exit that the configuration decides

The call in the assignment after the `return` runs only at runtime, not when type checking, and its errors are not reported.

## Files

`a.py`:
```python
from typing import TYPE_CHECKING
import b

def f() -> None:
    if TYPE_CHECKING:
        return
    value = b.helper()
```

`b.py`:
```python
def helper() -> int: return 1
```

## Check `a.py`

```expected
a: Solutions
b: Answers

(62 builtin demands hidden)
a -> b::Exports(is_special_export)
a -> b::Load(module_exists)
a -> b::Exports(export_exists)
a -> b::KeyExport(Name("helper"))
```
