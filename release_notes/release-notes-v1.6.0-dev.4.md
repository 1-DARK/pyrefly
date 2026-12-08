*Release date: December 08, 2026*

> **About dev releases**
> Dev releases (versions like `X.Y.Z-dev.N`) are non-stable snapshots cut periodically from trunk. They give early adopters a chance to try in-progress features and surface issues before the next stable release, but they don't carry the same stability or compatibility guarantees as a stable release — don't pin production projects to a dev version.

Pyrefly v1.6.0-dev.4 bundles **402 commits** from **25 contributors**.

---

## ✨ New & Improved

### Type Checking

- `finally` bodies are now checked on every path that leaves a `try` statement, including early `return`, `raise`, `break` and `continue`. Names that an early exit skipped are now reported as possibly unbound, and variables assigned after an early `return` no longer look wrongly narrowed.
- There is a new `partially-any-return` error kind, ignored by default. It flags a `return` that is only assignable to the declared return type because of a nested `Any`, such as returning `list[Any]` from a function declared `-> list[str]`.
- There is a new `overlapping-overload` check that reports shadowed overloads and unsafe partial overlaps. It is a warning by default and an error in strict mode. A lower-confidence `overlapping-overload-empty-variadic` kind is ignored by default. `pyrefly init` now migrates mypy and pyright overload settings to the new kinds.
- The `spec-compliant-overloads` flag and config option are now no-ops. They are kept only for backwards compatibility.
- Forwarding overloaded callables through `ParamSpec` (for example `subprocess.run` or `asyncio.to_thread`) now picks the right overload. Lambdas and inline list, dict and set literals get the right contextual types.
- Dict comprehensions passed to overloaded methods now keep their type hints. `changes.update({name: "removed" for name in names})` is no longer rejected.
- Constrained TypeVars that have been narrowed to one of their constraints now accept the concrete type in `return` statements and annotated assignments.
- Solving one constrained TypeVar against another, or a bounded TypeVar against a constrained one, is now sound. Pyrefly reports an error instead of silently keeping an unsafe answer.
- Negative `issubclass` narrowing keeps non-class members and `None`. `Never` stays `Never`, and `type[int] | str` stays `type[int] | str`.
- Constraint narrowing now works for `issubclass`, as it already did for `isinstance`.
- `operator.truth(x)` now narrows like `bool(x)`.
- Fixed-length tuple comparisons such as `(3, 12) <= (3, 14)` are checked lexicographically and no longer produce false `unsupported-operation` errors.
- Subscript assignment narrowing (`x[k] = v`) now applies only to `list`, `dict`, the `collections` containers and TypedDicts. This avoids unsound narrowing for user classes whose `__setitem__` transforms the stored value.
- Strings nested inside string annotations (such as `"list['int']"`) are now treated as forward references.
- Lambdas keep positional-only, keyword-only and variadic parameter kinds. Lambdas stored as class attributes now bind as methods, and lambdas in a class body can see the implicit `__class__`.
- Keyword unpacking (`**x`) accepts any object with `keys()` and `__getitem__`, not just full `Mapping` types.
- Unpacked arguments are now validated for `Any` and `...` callees.
- An explicit `__iter__ = None` is respected, so iterating such a class is an error.
- `namedtuple(..., rename=True)` now renames duplicate field names.
- Two-argument `super()` now accepts a bounded TypeVar as its second argument.
- A frozen class inheriting from a non-frozen `dataclass_transform` class is now reported.
- A method that reassigns an inherited method, such as `self.foo = self.foo`, no longer causes false receiver errors in subclasses. Class-level reads of such members find the parent's member.
- Syntax errors in unreachable code are now reported. These include misplaced `return`/`yield`/`await`, async generator misuse, irrefutable `match` alternatives and invalid type alias expressions.
- Nested async comprehensions are now checked on Python 3.10.
- Suppression comments now work on any line a multi-line diagnostic covers, not just its first line.
- Signature annotations on `@no_type_check` functions are no longer checked.
- `partially-unknown-type` no longer fires on function metadata such as `cached_property[Unknown]`.
- Constructors that initialize attributes through class-local helper methods, or through local functions called in the constructor, no longer produce false "never initialized" errors.
- Checking overload-heavy code is much faster. In our benchmark, `pyrefly check` on sympy dropped from 4.9 s to 2.9 s wall time (-40%).
- The bundled typeshed is upgraded, which fixes `Unknown` results from `a - b` and `a < b` on bare `datetime` values.

### Language Server

- Outgoing call hierarchy now shows calls nested inside other expressions. `outer(inner())` lists both `outer` and `inner`.
- Find References and incoming calls now include calls made through overridden methods, and an override's references list the declarations it overrides. Rename never touches base-class call sites.
- Completion items now show documentation in more places:
  - `Doc(...)` parameter docs from `Annotated` (as FastAPI uses) appear in completion items.
  - `name=` keyword-argument completions show that parameter's docs.
  - `from x import <name>` and match-class `attr=` completions show docstrings.
  - Auto-import items resolve their docstring on `completionItem/resolve`.
- Signature help now shows the right docstring for each overload. Docs for overloaded functions and function aliases are found even when imported from another module, and hover on an alias shows the aliased function's docstring.
- Parameter-name inlay hints now show that parameter's documentation as a tooltip.
- Hover now renders Google-style docstring sections (`Args:`, `Returns:`, `Raises:`, `Examples:`). Docstrings whose fields start on the opening line, or that sit next to code blocks, are handled correctly.
- "Implemented by" / "Overrides" code lenses keep their cached links while a refresh is cancelled, so they no longer flicker on save.
- The VS Code extension falls back to the Python extension when an old Python Environments extension exports no API. A failed interpreter lookup no longer makes the server ignore all of your settings.
- Pyrefly now supports `textDocument/semanticTokens/full/delta`, including on TSP connections. Editors receive only the changed tokens after each edit.
- A cancelled recheck no longer leaves stale answers behind. Modules that were queued are rechecked on the next run.

### Semantic Tokens

- Functions and methods now get the `async`, `static` and `abstract` modifiers at their definitions and at every reference. An `async def` hidden behind an unresolved decorator still gets `async`.
- Every name in a dotted decorator (`functools.cache`) now gets the `decorator` modifier.
- `declaration` is now set only on the first definition of a name. It is also set on the assignment that declares an attribute (`self.x = ...`). `def` and `class` names now also get the standard `definition` modifier.
- Library names get the new `builtin` modifier, alongside `defaultLibrary`. This covers builtin names, methods of standard-library classes including `str` literals, and implicit module globals such as `__name__` and `__file__`.
- Operators, `in`, and calls such as `len(x)` or `str(x)` that run a user-defined dunder method now get an `overridden` modifier. A union operand only counts if every member overrides the method.
- Type aliases now use the standard `type` token. Aliases of classes with constant names are classified as classes.
- Names in `__all__` strings get the token of the name they export. Lambda parameters get `parameter` tokens. Constant names get `readonly` however they are bound.
- Invalid escape sequences such as `\P` in `"C:\Program Files"` get an `invalid` modifier, and backslash line continuations no longer get an escape token.
- `None`, `True` and `False` inside string annotations are now colored like their unquoted forms.
- Several classifications were corrected:
  - Bound methods read through a module are functions.
  - Method aliases are methods.
  - Enum `.value` and `.name` are properties.
  - Special-form callees like `typing.TypeVar` are classes.

### Command Line & Configuration

- `pyrefly check` now caps terminal output at 50 diagnostics when stdout is a terminal. Use `--max-errors=N` to change the cap or `--show-all-errors` to remove it. Pipes, `--output` files and machine-readable formats always get every error, and the exit code and summary still count them all.
- When `pyrefly check <dir>` matches no files because the directory is outside `project-includes`, the error now says why and how to fix it.
- Baselines now apply per config when you check files under several configs, as the language server already does. Each config's baseline is matched relative to that config's directory. Baselines written by `--update-baseline` from a different directory may need to be regenerated once.
- `--report-scip` now gives project code in editable installs (`pip install -e .`) the same package name for definitions and references.
- The Glean indexer now names an inherited method read from a subclass object after its declaring class, and records uses of imports that reach `builtins`.
- The 32-bit ARM and ppc64le wheels no longer use jemalloc, which fixes their build failures.

### Third-Party Libraries & Stubs

- Django reverse relations now work across modules. List the model modules in the new `django-model-modules` option (#2071). Django `aggregate()` now returns precise types, including with `output_field` (#2052).
- factory_boy declaration decorators such as `post_generation` now type their first parameter as the produced model instead of the factory.
- Tensor-shape stubs:
  - `torch.randint` accepts list sizes. `Tensor.repeat`, `expand` and `tile` accept `list[int]`.
  - `Tensor.sum(axis=...)` and `Tensor.nansum` are supported.
  - In-place arithmetic and bitwise tensor methods now keep shapes, and the legacy tensor classes (`ByteTensor`, `IntTensor`, and others) and quantization schemes are available.
  - NumPy `Generator.choice`, `permutation`, `poisson` and `binomial` keep result shapes.
  - Structured arrays support field-name indexing.
  - NumPy 2.5 additions are supported: dtype members, `ndarray.sort(descending=...)`, `ndmax`, `device`/`like` keywords, `reduceat` keyword arguments, `out=` buffers on reductions, and copy-protocol members.
  - JAX arrays and many JAX APIs now carry dtypes.

---

## 🐛 Bug fixes

We closed **13** bug issues this release 👏

- **#5547:** Fixed a regression where negative `issubclass` narrowing widened `Never` to `object`, causing a false "`object` is not assignable to `type`" error. Non-class members of the subject are now kept.
- **#5486:** Fixed outgoing call hierarchy showing only the outermost call. `outer(inner())` now lists both `outer` and `inner`.
- **#5009:** Fixed overloaded `__new__` constructors (and other overloaded callables) picking the wrong overload when passed as a `Callable` argument to another function. Overload selection now goes through the normal argument matcher.
- **#5579:** Fixed a false `not-a-type` error when an exception tuple extended with `+=` was used in an `except` clause.
- **#5750:** Fixed syntax errors for `return <value>` in async generators and `yield from` in async functions going unreported in unreachable code.
- **#5733:** Fixed the first parameter of a factory_boy `@post_generation` hook being typed as the factory instead of the model. Attribute access like `self.<m2m>.add(...)` now resolves against the model.
- **#5661:** Fixed a missing error when a `frozen=True` class inherits from a non-frozen class created through `dataclass_transform`.
- **#3783:** Fixed a false error when a constrained TypeVar narrowed by `isinstance` was used where its concrete constraint is expected. For example, `return ""` after `isinstance(x, str)` is now accepted.
- **#5858:** Fixed "Implemented by" / "Overrides" code lens links disappearing and reappearing on every save, which made lines jump around.
- **#896:** Fixed a false `unsupported-operation` error on literal tuple comparisons like `(3, 12) <= (3, 14)`.
- And more! #4933, #5725, #5880

Thank-you to all our contributors who found these bugs and reported them! Did you know this is one of the most helpful contributions you can make to an open-source project? If you find any bugs in Pyrefly we want to know about them! Please open a bug report issue [here](https://github.com/pyrefly-org/pyrefly/issues).

---

## 📦 Upgrade

```bash
pip install --upgrade pyrefly==v1.6.0-dev.4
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

@stroxler, @kinto0, @rchen152, @samwgoldman, David Tolnay, @asukaminato0721, @remidbs, @TimonGaertner, @AlessandroRuggiero, @jakevdp, Claudionor Santos, @shahhamdihassan, @Quaden2307, @Sano007, @biplabku, @MarcoGorelli, @dhruvparanjape, @amyshi777, @javabster, @omkar-334, Tamer Mograbi, @Joald, @1-DARK, generatedunixname89002005307016, @Aayushyaash

---

*Please note: These release notes summarize major updates and features. For brevity, not all individual commits are listed.*
