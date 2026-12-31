# Unchecked suite that the configured platform rules out

The configuration sets the platform, which rules out the suite, so the call in it is not checked,
and nothing in `b` is demanded.

## Files

`pyrefly.toml`:
```toml
python-platform = "win32"
```

`a.py`:
```python
import sys
import b

def f() -> None:
    if sys.platform == "linux":
        value = b.helper()
```

`b.py`:
```python
def helper() -> int: return 1
```

## Check `a.py`

```expected
a: Solutions
b: Load

(87 builtin demands hidden)
a -> sys::Load(module_exists)
a -> b::Load(module_exists)
a -> sys::Exports(export_exists)
a -> sys::KeyExport(Name("platform"))
  sys -> collections.abc::Exports(is_special_export)
  sys -> _collections_abc::Exports(is_special_export)
  sys -> _typeshed::Exports(is_special_export)
  sys -> collections.abc::Exports(is_special_export)
  sys -> _collections_abc::Exports(is_special_export)
  sys -> typing_extensions::Exports(export_exists)
  sys -> typing_extensions::Exports(is_implicit_reexport)
  sys -> typing_extensions::Exports(get_deprecated)
  sys -> typing_extensions::KeyExport(Name("LiteralString"))
a -> sys::KeyExport(Name("platform"))
```
