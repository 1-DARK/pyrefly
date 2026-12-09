# Tests for the summary of unresolved imports

## Unresolved imports are most of the errors

```scrut {output_stream: stderr}
$ mkdir $TMPDIR/missing_most && cd $TMPDIR/missing_most && \
> printf 'skip-interpreter-query = true\n' > pyrefly.toml && \
> for m in a b c d e f g h i j; do echo "import missing_$m" >> main.py; done && \
> echo 'x: str = 1' >> main.py && \
> $PYREFLY check --output-format=omit-errors
 INFO Checking project configured at `*/missing_most/pyrefly.toml` (glob)
 INFO 11 errors
10 of 11 errors are unresolved imports, so Pyrefly is probably not using your project's Python environment.
  Configuration at `*/missing_most/pyrefly.toml` (glob)
    Using interpreter: <interpreter query skipped>
    Resolving imports from:
      Import root (inferred from project layout): "*/missing_most" (glob)
Set `search-path`, `site-packages-path`, or `python-interpreter-path` to fix this: https://pyrefly.org/en/docs/import-resolution/
Run `pyrefly dump-config` with the same arguments to see where each file resolves imports from.
[1]
```

## Unresolved imports are most of the errors, but there are few of them

```scrut {output_stream: stderr}
$ mkdir $TMPDIR/missing_few && cd $TMPDIR/missing_few && \
> printf 'skip-interpreter-query = true\n' > pyrefly.toml && \
> for m in a b c d e f g h i; do echo "import missing_$m" >> main.py; done && \
> $PYREFLY check --output-format=omit-errors
 INFO Checking project configured at `*/missing_few/pyrefly.toml` (glob)
 INFO 9 errors
[1]
```

## Unresolved imports are less than half of the errors

```scrut {output_stream: stderr}
$ mkdir $TMPDIR/missing_some && cd $TMPDIR/missing_some && \
> printf 'skip-interpreter-query = true\n' > pyrefly.toml && \
> for m in a b c d e f g h i j; do echo "import missing_$m" >> main.py; done && \
> for i in 1 2 3 4 5 6 7 8 9 10 11; do echo "x$i: str = 1" >> main.py; done && \
> $PYREFLY check --output-format=omit-errors
 INFO Checking project configured at `*/missing_some/pyrefly.toml` (glob)
 INFO 21 errors
[1]
```
