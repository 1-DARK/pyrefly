*Release date: December 15, 2026*

> **About dev releases**
> Dev releases (versions like `X.Y.Z-dev.N`) are non-stable snapshots cut periodically from trunk. They give early adopters a chance to try in-progress features and surface issues before the next stable release, but they don't carry the same stability or compatibility guarantees as a stable release — don't pin production projects to a dev version.

Pyrefly v1.6.0-dev.5 bundles **336 commits** from **24 contributors**.

---

## ✨ New & Improved

### Type Checking

- Code after a version-gated early exit (e.g. `if sys.version_info < (3, 14): return`) is now treated as inactive, so type errors in it are skipped.
- The tests of `if`/`elif` clauses that the configuration rules out (e.g. `sys.platform == "win32"` on Linux) are now checked, so errors in them are reported. Operands after a config-decided operand are no longer checked against the wrong platform.
- A name bound only in a suite the configuration rules out is now local in a function. Reading it reports it as uninitialized instead of "Could not find name" or silently reading the enclosing value.
- `global` handling is fixed. A module-level `global` no longer gives a false "Could not find name". A `global` plus a binding inside a function or class body now creates the module name correctly.
- Private-name access checks now strip leading underscores from class names, as Python's name mangling does. `self.__value` inside `class Base(_Base)` is no longer an error.
- Attribute access on `Literal` aliases now works.
- Generic member lookups and constructor calls like `Pair[U, T](...)` no longer give false errors, and `Self` binds to the right receiver. This removed many false positives on real-world code.
- Type alias expansion is now bounded and reports a dedicated complexity diagnostic. Closed fixed-tuple alias graphs such as `type Tn = tuple[Tprev, Tprev]` no longer blow up exponentially.
- `hasattr(x, "attr")` now narrows unions, and truthy and falsy attribute checks narrow parent unions when the attribute distinguishes members.
- `isinstance(x, float)` negative narrowing no longer removes an explicit `int` from `float | int | str`.
- Repeated simple conditions now narrow assigned variables, and relationships between narrows of different variables are tracked.
- Match patterns on an `object` subject now narrow to `Mapping[Any, Any]` or `Sequence[Any]`, so `case {"id": str(x)}` no longer errors.
- Calls to callables whose resolved return type is `TypeIs` or `TypeGuard` now narrow their argument. This covers callable objects, TypeVar-bound callables, callable unions and mixed overloads.
- `TypeIs` narrowing to a gradual generic keeps its type arguments (`Awaitable[int]` rather than `Awaitable[Any]`).
- Narrowing a union now keeps type-variable members by intersecting them with the target. Impossible members like `Pattern & AnyStr` disappear.
- Narrowing a class object with `issubclass` now gives `Never` instead of `type[Never]` when no class remains.
- TypeVar bounds are respected when selecting among callable union members.
- `__init_subclass__` keyword arguments are now checked for classes whose metaclass only forwards them (`ABC`, `Protocol` bases).
- Arguments to classes with an `Any` base, and to callables with a gradual `ParamSpec` tail such as `Callable[Concatenate[int, ...], R]`, are now inferred and checked.
- Subscripts and calls on `Never`, `Any` or `LiteralString` now check their operands, so errors inside them are reported.
- Narrowing on `x.get("key")` no longer collapses the container to `Never` when the key may be missing.
- `getattr(obj, name)` takes its attribute from the literal type of `name`, including `Final` constants and `Literal` parameters.
- Attribute assignment and `del` on a union fall back to `__setattr__`/`__delattr__` of the member lacking the attribute, fixing false "no attribute" errors.
- A `NewType` now has the attributes of `typing.NewType` (`__name__`, `__supertype__`).
- Attributes of special forms like `Optional.__or__` are now looked up on `typing._SpecialForm` instead of crashing.
- Control flow analysis is more accurate around loops.
  - A loop head drops stale narrows for names the loop reassigns.
  - The merge after a loop sees what the loop assigned.
  - A `for` loop that definitely runs exits with what its iterations leave.
  - A `break` no longer creates spurious phis, so empty containers get their type from first use.
- Walrus assignments are handled correctly in `elif` and `while` tests, and in defaults, bases, annotations, `case` guards and augmented-assignment targets.
- `and`/`or`/`not` in tests now keep each operand's paths. Names assigned by a walrus in a later operand are correctly reported as possibly uninitialized.
- Conditions stored in a variable now narrow more precisely, including attributes and joins with dead branches.
- Attribute narrows now join correctly. This fixes false "`NoneType` has no attribute" errors after assigning `Any`, and loop heads join attribute narrows written by back edges.
- Nested functions now see narrows from merges, and capture names read only in lambdas, comprehensions or `except` types.
- Every exit from an `except ... as e` clause now deletes `e`, so `print(e)` after a `break` no longer says "may be uninitialized".
- Chained comparisons (`a < b < c`) narrow each comparison's own left operand.
- Names that may be uninitialized after a `NoReturn` branch are now reported.
- Loops that grow a tuple (`acc = acc + (x,)`) no longer cause runaway recursion. `non-convergent-recursion` warnings dropped sharply (e.g. 477 to 33 across 14 packages).
- Bound methods of overloads without an implementation (like `re.compile(...).match`) no longer turn code after a join into `Never`.
- Fixed a binder panic ("key lacking binding") for `while`/`break` loops that read an undeclared module global.
- Fixed a solver hang for a bounded type parameter on a class with an `Any` base.
- Legacy type parameters (`TypeVar` etc.) are now resolved during solving.
  - A type variable is the same parameter however it is spelled (`T` vs `foo.T`).
  - A nested class reusing an outer class's type variable under another spelling is reported.
  - A binding crash with several `__init__` overloads is fixed.

### Language Server

- Config file parse and validation errors and warnings in `pyproject.toml` and `pyrefly.toml` now show up as diagnostics on the config file, and clear when you fix it.
- Go-to-definition no longer lands in `-stubs` packages when source is available. `import yaml` and `yaml.load` now go to the source when both `yaml` and `yaml-stubs` are installed.
- Hover now shows docstrings for attributes assigned in methods (e.g. `self.width = width` followed by a string literal).
- Hover's narrowing explanation now lists every narrow in the chain a read sees, not just the last.
- Go-to-definition, hover and semantic tokens on a read after a loop now go to the value entering the loop.
- Inlay-hint annotation edits are no longer withheld when the hint can be written without naming a function-local class. Return-type inlay hints now show a generic alias's type parameters.
- "Implemented by"/"Overrides" code lens links keep valid positions across edits, and cancellation no longer clears unaffected links.
- Rename and find-references now treat methods defined inside `if`/`else`/`try`/`except`/`with` blocks in a class body as methods.
- Rename and find-references handle import aliases properly.
  - `from m import x as y` resolves to the imported symbol.
  - Renames stop at renamed re-exports, so `main.py` no longer breaks when `mid.py` renames.
  - `import lib as alias` resolves to the module.
- TypedDict string keys (subscripts and dict displays) are now renamed together with their field.
- Keyword arguments now resolve to the invoked constructor parameter, so renaming from `A(x=1)` reaches `__new__`, inherited `__init__`, dataclass fields and `__call__`. Class pattern keywords (`case A(x=1)`) count as attribute references.
- Renaming a parameter of an overloaded function or method now renames it across every signature and the implementation. Renaming an overloaded function renames every `@overload`.
- `global` and `nonlocal` names are linked to the captured definition, so rename from any occurrence renames all of them.
- Rename and find-references from a module attribute (`lib.target`) now include uses of the name inside its own module.
- Stub and source declarations are paired, so rename and find-references give the same results from the `.py`, the `.pyi` or a consumer. Files outside your project are still never edited.
- Renaming a class member now also renames the members it overrides, and their overrides and accesses. Renaming a member that overrides a bundled-stub or site-packages member, or renaming a dunder name, is refused with an explanation.
- Find references and rename now cover importers that use a file's other module name (e.g. `foo` and `src.api.foo` when both roots are on the search path). Safe delete counts them too.
- `global` declarations now count as occurrences in rename and find-references.
- Lambda body types and literal subscript index types are now recorded for IDE features, and a deprecated function returned by a lambda body is reported.

### Imports & Configuration

- Relative imports now resolve in files outside every import root, such as a `tests/` package beside `src/` in a project with a `[tool.pyrefly]` section.
- With `enable-fallback-search-path = true`, files inside a regular package (e.g. `tests/test_a.py` where `tests/` has `__init__.py`) are now named from the first ancestor outside any package, so their relative imports resolve.
- The `fallback-search-path-relative-import` warning is no longer reported for relative imports.
- `pyrefly check` now prints a hint when most errors are unresolved imports. It says Pyrefly is probably not using your project's Python environment, shows each config's interpreter and import-resolution settings, and links the docs. It goes to stderr, and `--summary=none` hides it.
- A partial stub package that doesn't provide a module no longer hides the bundled stub (e.g. `six`).
- File-level `# pyrefly: ignore-errors` directives are now honored after any module docstring form and with a trailing `# reason` comment. Text inside strings can no longer look like a directive.
- Moving a name into or out of an `if __name__ == "__main__":` guard now correctly clears stale "cannot import" errors in dependents.
- Pyrefly's crates are now published to crates.io with each PyPI release.

### Third-Party Libraries

- Django: output field types (`Count`, `ExpressionWrapper`, aggregates with `output_field`) are no longer `Unknown` with recent django-stubs.
- Django: `HttpRequest.user` and `get_user_model()` now use `AUTH_USER_MODEL`, and authentication checks narrow the user type.
- Django: managers built with `Manager.from_queryset(...)` now expose the queryset's methods, including in completions, subclasses and `self`.
- pytest: the fixture parameter annotation now uses the yielded value type for `yield` fixtures (including aliases, async fixtures, `yield from` and `conftest.py`).
- NumPy stubs: `np.diag` accepts flat and nested sequences, and `np.diff` tracks the changed axis length.
- NumPy stubs: `ndarray.__array__` keeps the dtype, fixing wrong dtypes from `ediff1d`, `repeat` and `concatenate`.
- NumPy stubs: `Generator.chisquare` and `standard_t` keep shapes, `dtype.names` and `dtype.fields` are declared, and the matrix overload of `ndarray.trace()` returns `Any`.
- Stub generation now keeps assignments with no inferred type as `Incomplete` (and `ClassVar[Incomplete]` in classes) instead of dropping them.

### Tensor Shapes

- Unknown `int` extents are now accepted against arithmetic dimensions like `N + 1`, regardless of argument order.
- Suspicious right-aligned broadcast rank promotion is now an error by default, and a broader implicit-promotion diagnostic is available as opt-in.
- `nn.Sequential` concatenation now preserves module packs, and in-place concatenation reports stale types on aliases through a dedicated, suppressible error.

### Performance

- Failed nested constructor-argument inference is now cached, fixing exponential blowup. A 12-level case went from 199 s to 2 ms.
- Type alias graphs like `type Tn = tuple[Tprev, Tprev]` now use compact references. A 30-root replay went from a 40 s timeout at 6.5 GiB to 0.11 s at 70 MiB.
- Guarded-initialization tracking is now linear instead of cubic at merges. A 5,000-statement function that took over four minutes is now fast.
- Attribute assignment on large unions is now linear. A ~800-member union previously took most of a 116 s check.
- Directory module candidates are indexed once, cutting CPU use by about 5% on PyTorch.
- Name reads now live in a separate table, giving about 29% fewer main-table keys and 2.9% fewer instructions on stdlib.

---

## 🐛 Bug fixes

We closed **25** bug issues this release 👏

- **#5917:** Pyrefly now reports invalid `__init_subclass__` keyword arguments when subclassing an `ABC` or a `Protocol`.
- **#5594:** Fixed relative imports (e.g. `from .sub.helpers import X`) failing in files outside the import root, such as a `tests/` package, once a `[tool.pyrefly]` config existed. These imports now resolve.
- **#5864:** Fixed a false `no-access` error when a private name like `self.__value` was accessed in `class Base(_Base)`. Pyrefly now strips leading underscores from class names the way Python's name mangling does.
- **#5593:** Fixed `copy.replace` being rejected after a version-gated early exit (e.g. `if sys.version_info < (3, 13): return`) while `from copy import replace` was accepted. Code after such an exit is now treated as inactive.
- **#5826:** Fixed `isinstance(x, float)` negative narrowing wrongly removing an explicitly declared `int` from `float | int | str`, which hid real errors and caused false `unnecessary-type-conversion` reports.
- **#5840:** Fixed a false "Expected `__getitem__` to be a callable, got `Never`" error on a mapping pattern like `case {"id": str(x)}` against an `object` subject. The subject now narrows to `Mapping[Any, Any]`.
- **#5809:** Fixed callable objects whose `__call__` returns `TypeIs[...]` or `TypeGuard[...]` not narrowing the argument. Calls now narrow based on the resolved return type.
- **#5858:** Fixed "Implemented by"/"Overrides" code lens links disappearing and reappearing on save, which made lines jump around. Links now keep valid positions across edits.
- **#5767:** Fixed attribute writes inside a loop (e.g. `self.count += 1`) being ignored after the loop, which caused false positives like a divide-by-zero warning. The attribute's type after the loop now reflects the loop's writes.
- **#5075:** Fixed renaming an overloaded function leaving the `@overload` stubs with the old name. Rename now updates every overload and the implementation.
- **#4728:** Fixed go-to-definition on `import yaml` landing in `yaml-stubs` instead of the source when both packages are installed. It now goes to the source module.
- And more! #5658, #2496, #2930, #5701, #4744, #5763, #5342, #1489, #5582, #5139, #4823, #4887, #5498, #5511

Thank-you to all our contributors who found these bugs and reported them! Did you know this is one of the most helpful contributions you can make to an open-source project? If you find any bugs in Pyrefly we want to know about them! Please open a bug report issue [here](https://github.com/pyrefly-org/pyrefly/issues).

---

## 📦 Upgrade

```bash
pip install --upgrade pyrefly==1.6.0-dev.5
```

### How to safely upgrade your codebase

Upgrading the version of Pyrefly you're using or a third-party library you depend on can reveal new type errors in your code. Fixing them all at once is often unrealistic. We've written scripts to help you temporarily silence them. After upgrading, follow these steps:

1. `pyrefly check --suppress-errors`
2. Run your code formatter of choice
3. `pyrefly check --remove-unused-ignores`
4. Repeat until you achieve a clean formatting run and a clean type check.

This will add `# pyrefly: ignore` comments to your code, enabling you to silence errors and return to fix them later. This can make the process of upgrading a large codebase much more manageable.

Read more about error suppressions in the [Pyrefly documentation](https://pyrefly.org/en/docs/error-suppressions/).

---

## 🖊️ Contributors this release

@samwgoldman, @rchen152, @kinto0, @stroxler, generatedunixname2066905484085733, Crate Captain, @asukaminato0721, @shahhamdihassan, RoboCrab, @cdeil, @Harshal96, @dhruvparanjape, Ben Carr, @1-DARK, David Tolnay, @remidbs, Benjamin Carr, @AlessandroRuggiero, @mfish33, @nitishagar, Katherine Zak, @MarcoGorelli, @tommyming, @TimonGaertner

---

*Please note: These release notes summarize major updates and features. For brevity, not all individual commits are listed.*
