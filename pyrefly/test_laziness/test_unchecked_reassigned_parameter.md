# Unchecked reassignment of a parameter

The reassignment after the `return` never runs, and its errors are not reported, but the join of
every value of the parameter, which reads from other scopes see, includes it.

## Files

`a.py`:
```python
import b

def f(x: int) -> None:
    return
    x = b.helper()
```

`b.py`:
```python
def helper() -> int: return 1
```

## Check `a.py`

```expected
a: Solutions
b: Answers

(12 builtin demands hidden)
a -> b::Exports(is_special_export)
a -> b::Load(module_exists)
a -> b::Exports(export_exists)
a -> b::KeyExport(Name("helper"))
```
