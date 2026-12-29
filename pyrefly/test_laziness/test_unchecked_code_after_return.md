# Unchecked code after a `return`

The call in the assignment after the `return` never runs, and its errors are not reported.

## Files

`a.py`:
```python
import b

def f() -> None:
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

(9 builtin demands hidden)
a -> b::Exports(is_special_export)
a -> b::Load(module_exists)
a -> b::Exports(export_exists)
a -> b::KeyExport(Name("helper"))
```
