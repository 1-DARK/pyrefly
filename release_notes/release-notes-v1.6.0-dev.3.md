*Release date: December 07, 2026*

> **About dev releases**
> Dev releases (versions like `X.Y.Z-dev.N`) are non-stable snapshots cut periodically from trunk. They give early adopters a chance to try in-progress features and surface issues before the next stable release, but they don't carry the same stability or compatibility guarantees as a stable release — don't pin production projects to a dev version.

Pyrefly v1.6.0-dev.3 bundles **317 commits** from **22 contributors**.

---

## ✨ New & Improved

### Type Checking

- Code in a `finally` body is now checked on every path that leaves its `try` statement, including early `return`, `raise`, `break` and `continue`. Names that an early exit could leave unassigned are reported as possibly unbound, and branches are no longer wrongly reported as unreachable.
- New `partially-any-return` error kind (ignored by default). It flags a `return` that only matches the declared type because of a nested `Any`, such as returning `list[Any]` from a function declared `-> list[str]`.
- `overlapping-overload` now warns by default (and errors in strict mode) for overloads that are shadowed by an earlier overload or that overlap unsafely. A lower-confidence `overlapping-overload-empty-variadic` kind stays ignored by default. `pyrefly init` migrates your mypy and pyright overlapping-overload settings.
- The `spec-compliant-overloads` option is deprecated. The flag and config option are still accepted but now do nothing.
- Syntax errors that Python reports at compile time are now reported even in unreachable or inactive code. This covers `return` or `yield` in the wrong place, `await` and `async` misuse, nested async comprehensions on Python 3.10, irrefutable `match` alternatives, and invalid type alias expressions.
- Negative `issubclass` narrowing keeps non-class members (including `None`) instead of dropping or widening them. Constraint narrowing now works for `issubclass` as well as `isinstance`.
- `operator.truth(x)` now narrows like `bool(x)`.
- Fixed a false positive in `match` statements with union patterns.
- Constrained TypeVars are now sound when solved against other TypeVars: a bounded TypeVar is promoted to the matching constraint, and constrained TypeVars must have exactly matching constraints.
- A TypeVar narrowed to one of its constraints is now accepted in returns and annotated assignments.
- A frozen class that inherits from a non-frozen `dataclass_transform` class is now reported.
- `functools.total_ordering` now works on dataclasses that generate their own comparison methods.
- Exception tuples extended with `+=` are accepted in `except` clauses.
- Strings nested inside string annotations, like `"list['int']"`, are now treated as forward references.
- Lambdas now keep positional-only, keyword-only and variadic parameter kinds, so calls and callback context are checked correctly.
- Lambdas stored as class attributes now bind as methods on instance access, and lambdas in a class body can see the implicit `__class__`.
- Keyword unpacking (`**x`) now accepts any object with `keys()` and `__getitem__`, not just `Mapping` subclasses.
- Callable assignability is stricter and more accurate for positional-only parameters, duplicate keyword binding and `**kwargs` tails.
- Overloaded functions and constructors forwarded through `ParamSpec` (for example `subprocess.run` via a wrapper) now select the correct overload, including for lambdas and inline container literals.
- Attributes initialized in helper methods called from `__init__`, or in a local function called from it, no longer produce "uninitialized attribute" errors. Definitions inside nested functions that are never called no longer count as initialization.
- Inherited methods that a method reassigns (like `self.foo = self.foo`) now bind to `Self`, and class-level reads such as `C.x` find the parent's member.
- `namedtuple(..., rename=True)` now renames duplicate field names as well as illegal ones.
- Subscript assignment narrowing (`x[k] = v`) now applies only to known standard-library containers and TypedDicts. User classes and subclasses no longer narrow. `Counter` and `deque` now do, and `bytearray` and `memoryview` do not.
- Function metadata, such as the descriptor class behind `cached_property`, is no longer reported as `partially-unknown-type`.
- Bounds and defaults of type parameters are evaluated on demand. Mutually recursive bounds now keep their type arguments, and `partially-unknown-type` no longer fires on values typed by a TypeVar whose bound contains an implicit `Any`.
- Bundled typeshed is upgraded, fixing `Unknown` results from subtracting or comparing bare `datetime` objects.

### Language Server

- Find references and incoming calls on a method now include calls made through the methods it overrides. An override's references also list the declarations it overrides.
- Outgoing call hierarchy now includes calls nested inside other expressions, such as `inner` in `outer(inner())`.
- Completion items now show documentation in many more places:
  - `Doc(...)` parameter docs (as used by FastAPI), on name and attribute completions;
  - parameter docs on `name=` keyword-argument completions;
  - docstrings on `from x import <name>` completions, with correct kinds for re-exports;
  - docstrings on match-class `attr=` completions;
  - docstrings on auto-import completions, resolved on demand.
- Signature help shows each overload's own docstring. Signature help, hover and completion now find docs for overloaded functions imported from other modules and for function aliases.
- Hovering a function alias shows the aliased function's docstring.
- Hovering a parameter-name inlay hint shows that parameter's documentation.
- Semantic token delta requests (`textDocument/semanticTokens/full/delta`) are now supported over both LSP and TSP, so editors receive much smaller responses after each edit in large files.
- The VS Code extension no longer ignores all your settings when an older Python Environments extension exports no API. It falls back to the Python extension, and keeps your settings if an interpreter lookup fails.

### Semantic Highlighting

- Functions get `async`, `static` and `abstract` modifiers at their definitions and every reference. This includes an `async def` whose decorator hides its type.
- Names from `builtins` get a new `builtin` modifier alongside `defaultLibrary`. Methods of standard-library classes (including `str` literals) and implicit module globals like `__name__` get the library modifiers too.
- The `declaration` modifier is now set only on the first definition of a name, including attribute declarations such as `self.x = ...` in `__init__`. `with`, `except` and `match` targets that rebind a name no longer get it. `def` and `class` statements also get `definition`.
- Every name in a dotted decorator gets the `decorator` modifier.
- Classification is more accurate in several cases:
  - type aliases use the `type` token;
  - aliases of classes with constant names are classes;
  - `Enum.value` and `.name` are properties;
  - bound methods and aliases of methods are methods;
  - module-level names bound to bound methods are functions;
  - special forms like `typing.TypeVar` are classes;
  - lambda parameters get `parameter` tokens;
  - every variable with a constant name is `readonly`.
- Operators, comparisons, augmented assignments and builtin calls (like `len(x)`) that run a user-defined dunder method get an `overridden` modifier.
- Names in `__all__` strings get the token of the name they export. `None`, `True` and `False` in string annotations get a constant-style token.
- Invalid escape sequences such as `\P` in `"C:\Program Files"` get an `invalid` modifier, and backslash line continuations no longer get escape tokens.

### Framework & Library Support

- Django: new `django-model-modules` config option enables reverse relations across modules.
- Django: `aggregate()` now returns precise types, including with `output_field`.
- factory_boy: the first parameter of `@factory.post_generation` hooks and other declaration decorators is now typed as the produced model.
- PyTorch stubs:
  - `torch.randint` accepts list sizes;
  - `repeat`, `expand` and `tile` accept `list[int]`;
  - `Tensor.sum` accepts `axis`, and `Tensor.nansum` is declared;
  - the in-place arithmetic and bitwise methods (`mul_`, `sub_`, `bitwise_and_` and others) preserve shapes;
  - the missing legacy tensor classes (`IntTensor`, `DoubleTensor` and others) and quantization schemes are available.
- NumPy stubs:
  - `Generator.choice`, `permutation`, `poisson` and `binomial` infer result shapes;
  - structured arrays support field access by name;
  - added dtype members (`name`, `kind`, `itemsize`, `type` and the layout properties) plus dtype subscripting, ordering and `newbyteorder`;
  - the scalar common members;
  - `ndarray.sort(descending=...)`, `ndmax`, `out=` buffers in reductions, `ndarray.view` with dtype and type, and the copy protocol;
  - `ufunc.reduceat(indices=...)`;
  - device/like keywords on constructors, and an explicit `None` modulus in power.
- JAX stubs: `jax.Array` and array constructors now track dtypes.

### CLI & Configuration

- `pyrefly check` now shows at most 50 diagnostics when output goes to a terminal in text formats, followed by a summary of the hidden count. Use `--show-all-errors` to remove the cap or `--max-errors=N` to change it. Pipes, `--output` files, machine-readable formats, the summary line and the exit code are unaffected.
- When `pyrefly check <dir>` matches no files because the directory is outside `project-includes`, the error now explains why and how to fix it. Docs are updated to match.
- Checking files from several configs now applies each config's own baseline. `--update-baseline`, `--prune-baseline` and `--error-stale-baseline` work per config. **Behavior change:** a config's baseline rows are now always relative to that config's directory, so baselines written from another working directory should be regenerated once with `--update-baseline`.
- `--report-scip` now gives references to project code in an editable install the same package as their definitions.

### Performance

- Overloaded functions no longer pull their implementation bodies into every call's inference. Checking sympy with default threads dropped from 224 s to 104 s of CPU time (-54%) and from 4.9 s to 2.9 s wall time (-40%).
- Loop-heavy code uses much less memory. A synthetic file with 20,000 loops dropped from 532 MB to 125 MB peak memory, and a 2,000-loop file now checks in 159 ms instead of 253 ms.
- Applying error suppressions is faster, with files that have about 1,000 suppression comments finishing in 73 ms instead of 263 ms.

---

## 🐛 Bug fixes

We closed **11** bug issues this release 👏

- **#5547:** Fixed a false positive where negative `issubclass` narrowing widened `Never` to `object`, causing an "`object` is not assignable to `type`" error on a later `issubclass` call. `Never` now stays `Never`, and non-class members of a union are preserved.
- **#5486:** Fixed call hierarchy's "show outgoing calls" listing only the outer call in `outer(inner())`. Calls nested in arguments, conditions, comprehensions and keyword arguments are now included.
- **#5009:** Fixed inconsistent overload selection when a type with overloaded `__new__` was passed as a callable argument or forwarded through a `ParamSpec`. The correct overload and return type are now inferred.
- **#5579:** Fixed a false `not-a-type` error when an exception tuple extended with `+=` was used in an `except` clause.
- **#5750:** Fixed `return` with a value in an async generator, and `yield from` in an async function, going unreported in unreachable code. They are now reported as syntax errors, as at runtime.
- **#5733:** Fixed `@factory.post_generation` hooks in factory_boy treating their first parameter as the factory. It is now typed as the produced model, so `self.<field>.add(...)` type-checks.
- **#5661:** Fixed a missing error when a `frozen=True` class inherits from a non-frozen class created through `dataclass_transform`. Pyrefly now reports `invalid-inheritance`, as the typing spec requires.
- **#3783:** Fixed false errors when a constrained TypeVar was narrowed to a concrete type, such as `return ""` after `isinstance(x, str)`. Returns and annotated assignments now accept the narrowed constraint.
- And more! #4933, #5725, #5880

Thank-you to all our contributors who found these bugs and reported them! Did you know this is one of the most helpful contributions you can make to an open-source project? If you find any bugs in Pyrefly we want to know about them! Please open a bug report issue [here](https://github.com/pyrefly-org/pyrefly/issues).

---

## 📦 Upgrade

```bash
pip install --upgrade pyrefly==1.6.0-dev.3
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

@stroxler, @kinto0, @rchen152, @samwgoldman, David Tolnay, @asukaminato0721, @remidbs, @TimonGaertner, @AlessandroRuggiero, @shahhamdihassan, @Quaden2307, @Sano007, @biplabku, @MarcoGorelli, @dhruvparanjape, @amyshi777, @javabster, @jakevdp, @omkar-334, Tamer Mograbi, @Joald, @1-DARK

---

*Please note: These release notes summarize major updates and features. For brevity, not all individual commits are listed.*
