# Unchecked last statement after a `return`

The call after the `return` never runs, and its errors are not reported, but it is the last
statement of `f`, and whether `f` can return implicitly depends on whether that call returns, so
checking `f` asks for its type.

## Files

`a.py`:
```python
import b

def f() -> None:
    return
    b.helper()
```

`b.py`:
```python
def helper() -> int: return 1
```

## Check `a.py`

```expected
a: Solutions
b: Answers

(32 builtin demands hidden)
a -> b::Exports(is_special_export)
a -> b::Load(module_exists)
a -> b::Exports(export_exists)
a -> b::KeyExport(Name("helper"))
```
