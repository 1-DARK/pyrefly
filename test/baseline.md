# Tests for baseline configuration

## Baseline in pyrefly.toml suppresses matching errors

```scrut {output_stream: stderr}
$ mkdir -p $TMPDIR/baseline_test && \
> echo "x: str = 1" > $TMPDIR/baseline_test/bad.py && \
> echo '{"errors": [{"line": 1, "column": 10, "stop_line": 1, "stop_column": 11, "path": "bad.py", "code": -2, "name": "bad-assignment", "description": "test", "concise_description": "test"}]}' > $TMPDIR/baseline_test/baseline.json && \
> echo 'baseline = "baseline.json"' > $TMPDIR/baseline_test/pyrefly.toml && \
> cd $TMPDIR/baseline_test && $PYREFLY check
 INFO Checking project configured at `*/pyrefly.toml` (glob)
 WARN *Pyrefly selected `*` from PATH.* (glob)
 INFO 0 errors
[0]
```

## Without baseline config, errors are shown

```scrut {output_stream: stdout}
$ mkdir -p $TMPDIR/no_baseline && \
> echo "z: str = 1" > $TMPDIR/no_baseline/bad.py && \
> touch $TMPDIR/no_baseline/pyrefly.toml && \
> cd $TMPDIR/no_baseline && $PYREFLY check --output-format=min-text
ERROR *bad.py* ?bad-assignment? (glob)
[1]
```

## CLI --baseline flag overrides config baseline

```scrut {output_stream: stderr}
$ mkdir -p $TMPDIR/baseline_override && \
> echo "a: str = 1" > $TMPDIR/baseline_override/bad.py && \
> echo '{"errors": []}' > $TMPDIR/baseline_override/empty_baseline.json && \
> echo '{"errors": [{"line": 1, "column": 10, "stop_line": 1, "stop_column": 11, "path": "bad.py", "code": -2, "name": "bad-assignment", "description": "test", "concise_description": "test"}]}' > $TMPDIR/baseline_override/real_baseline.json && \
> echo 'baseline = "empty_baseline.json"' > $TMPDIR/baseline_override/pyrefly.toml && \
> cd $TMPDIR/baseline_override && $PYREFLY check --baseline=real_baseline.json
 INFO Checking project configured at `*/pyrefly.toml` (glob)
 WARN *Pyrefly selected `*` from PATH.* (glob)
 INFO 0 errors
[0]
```

## Baseline path is resolved relative to config file

Rows in the baseline are relative to the config's directory, not the current directory.

```scrut {output_stream: stderr}
$ mkdir -p $TMPDIR/baseline_relative/subdir && \
> echo "b: str = 1" > $TMPDIR/baseline_relative/subdir/bad.py && \
> echo '{"errors": [{"line": 1, "column": 10, "stop_line": 1, "stop_column": 11, "path": "subdir/bad.py", "code": -2, "name": "bad-assignment", "description": "test", "concise_description": "test"}]}' > $TMPDIR/baseline_relative/my_baseline.json && \
> echo 'baseline = "my_baseline.json"' > $TMPDIR/baseline_relative/pyrefly.toml && \
> cd $TMPDIR/baseline_relative/subdir && $PYREFLY check bad.py
 WARN *Pyrefly selected `*` from PATH.* (glob)
 INFO 0 errors
[0]
```

## Updating a baseline uses the path from pyproject.toml

```scrut {output_stream: stdout}
$ mkdir -p $TMPDIR/baseline_update_from_pyproject && \
> echo "x: str = 1" > $TMPDIR/baseline_update_from_pyproject/bad.py && \
> printf '[tool.pyrefly]\nbaseline = "baseline.json"\n' > $TMPDIR/baseline_update_from_pyproject/pyproject.toml && \
> cd $TMPDIR/baseline_update_from_pyproject && \
> $PYREFLY check --update-baseline --output-format=min-text
ERROR *bad.py* ?bad-assignment? (glob)
[1]
```

```scrut {output_stream: stdout}
$ grep '"name": "bad-assignment"' $TMPDIR/baseline_update_from_pyproject/baseline.json
      "name": "bad-assignment",
[0]
```

The default `full` format includes matching and informational fields.

```scrut {output_stream: stdout}
$ $JQ -c '.errors[0] | keys' $TMPDIR/baseline_update_from_pyproject/baseline.json
["column","concise_description","name","path","severity"]
[0]
```

The baseline format omits legacy display fields.

```scrut {output_stream: stdout}
$ grep -cE '"(line|stop_line|stop_column|code|description)"' $TMPDIR/baseline_update_from_pyproject/baseline.json
0
[1]
```

## Updating a baseline requires a path from the CLI or configuration

```scrut {output_stream: stderr}
$ mkdir -p $TMPDIR/baseline_update_without_path && \
> echo "x: str = 1" > $TMPDIR/baseline_update_without_path/bad.py && \
> touch $TMPDIR/baseline_update_without_path/pyrefly.toml && \
> cd $TMPDIR/baseline_update_without_path && \
> $PYREFLY check bad.py --update-baseline --summary=none
`--update-baseline` requires a baseline file set by `--baseline` or configuration
[1]
```

## `--update-baseline` populates an empty baseline file

```scrut {output_stream: stdout}
$ mkdir -p $TMPDIR/baseline_update_empty && \
> echo "x: str = 1" > $TMPDIR/baseline_update_empty/bad.py && \
> printf '' > $TMPDIR/baseline_update_empty/baseline.json && \
> touch $TMPDIR/baseline_update_empty/pyrefly.toml && \
> cd $TMPDIR/baseline_update_empty && \
> $PYREFLY check bad.py --baseline=baseline.json --update-baseline --output-format=min-text
ERROR *bad.py* ?bad-assignment? (glob)
[1]
```

```scrut {output_stream: stdout}
$ grep '"name": "bad-assignment"' $TMPDIR/baseline_update_empty/baseline.json
      "name": "bad-assignment",
[0]
```

## Updating a baseline records unused `# type: ignore` errors

```scrut {output_stream: stdout}
$ mkdir -p $TMPDIR/baseline_unused_type_ignore_update && \
> echo "# type: ignore" > $TMPDIR/baseline_unused_type_ignore_update/bad.py && \
> touch $TMPDIR/baseline_unused_type_ignore_update/pyrefly.toml && \
> cd $TMPDIR/baseline_unused_type_ignore_update && \
> $PYREFLY check --error=unused-type-ignore --baseline=baseline.json --update-baseline --output-format=min-text
ERROR *bad.py* ?unused-type-ignore? (glob)
[1]
```

```scrut {output_stream: stdout}
$ grep '"name": "unused-type-ignore"' $TMPDIR/baseline_unused_type_ignore_update/baseline.json
      "name": "unused-type-ignore",
[0]
```

## A baselined unused `# type: ignore` error is suppressed

```scrut {output_stream: stdout}
$ mkdir -p $TMPDIR/baseline_unused_type_ignore_check && \
> echo "# type: ignore" > $TMPDIR/baseline_unused_type_ignore_check/bad.py && \
> echo '{"errors": [{"line": 1, "column": 1, "stop_line": 1, "stop_column": 2, "path": "bad.py", "code": -2, "name": "unused-type-ignore", "description": "test", "concise_description": "test"}]}' > $TMPDIR/baseline_unused_type_ignore_check/baseline.json && \
> touch $TMPDIR/baseline_unused_type_ignore_check/pyrefly.toml && \
> cd $TMPDIR/baseline_unused_type_ignore_check && \
> $PYREFLY check --error=unused-type-ignore --baseline=baseline.json --output-format=min-text
[0]
```

## Each config's baseline applies to the files under that config

A check of files under several configs applies each config's baseline to the files
of that config, with rows relative to the config's directory. Here each baseline
lists the error of its project relative to the config's directory, and every row
matches.

```scrut {output_stream: stdout}
$ mkdir -p $TMPDIR/baseline_multi_config/a $TMPDIR/baseline_multi_config/b && \
> cd $TMPDIR/baseline_multi_config && \
> echo "x: str = 1" > a/x.py && echo "y: str = 1" > b/y.py && \
> echo 'baseline = "baseline.json"' > a/pyrefly.toml && cp a/pyrefly.toml b/pyrefly.toml && \
> echo '{"errors": [{"column": 10, "path": "x.py", "name": "bad-assignment", "concise_description": "test"}]}' > a/baseline.json && \
> echo '{"errors": [{"column": 10, "path": "y.py", "name": "bad-assignment", "concise_description": "test"}]}' > b/baseline.json && \
> $PYREFLY check a/x.py b/y.py --output-format=min-text
[0]
```

A project checked with `--config` from another directory also matches rows relative
to the config's directory.

```scrut {output_stream: stdout}
$ cd $TMPDIR/baseline_multi_config && \
> $PYREFLY check --config b/pyrefly.toml --output-format=min-text
[0]
```

Rows relative to the current directory do not match.

```scrut {output_stream: stdout}
$ mkdir -p $TMPDIR/baseline_multi_config_cwd/a $TMPDIR/baseline_multi_config_cwd/b && \
> cd $TMPDIR/baseline_multi_config_cwd && \
> echo "x: str = 1" > a/x.py && echo "y: str = 1" > b/y.py && \
> echo 'baseline = "baseline.json"' > a/pyrefly.toml && cp a/pyrefly.toml b/pyrefly.toml && \
> echo '{"errors": [{"column": 10, "path": "a/x.py", "name": "bad-assignment", "concise_description": "test"}]}' > a/baseline.json && \
> echo '{"errors": [{"column": 10, "path": "b/y.py", "name": "bad-assignment", "concise_description": "test"}]}' > b/baseline.json && \
> $PYREFLY check a/x.py b/y.py --output-format=min-text
ERROR a/x.py:1:10-11: `Literal[1]` is not assignable to `str` [bad-assignment]
ERROR b/y.py:1:10-11: `Literal[1]` is not assignable to `str` [bad-assignment]
[1]
```

## `--update-baseline` writes each config's baseline

`--update-baseline` writes the baseline of each config, with the rows of that
config's files relative to the config's directory.

```scrut {output_stream: stdout}
$ mkdir -p $TMPDIR/baseline_multi_update/a $TMPDIR/baseline_multi_update/b && \
> cd $TMPDIR/baseline_multi_update && \
> echo "x: str = 1" > a/x.py && echo "y: str = 1" > b/y.py && \
> echo 'baseline = "baseline.json"' > a/pyrefly.toml && cp a/pyrefly.toml b/pyrefly.toml && \
> $PYREFLY check a/x.py b/y.py --update-baseline --output-format=min-text
ERROR a/x.py:1:10-11: `Literal[1]` is not assignable to `str` [bad-assignment]
ERROR b/y.py:1:10-11: `Literal[1]` is not assignable to `str` [bad-assignment]
[1]
```

```scrut {output_stream: stdout}
$ cd $TMPDIR/baseline_multi_update && cat */baseline.json | $JQ -c '[.errors[].path]'
["x.py"]
["y.py"]
[0]
```

A later check matches every row of both baselines.

```scrut {output_stream: stderr}
$ cd $TMPDIR/baseline_multi_update && \
> $PYREFLY check a/x.py b/y.py --error-stale-baseline --summary=none || echo "exit $?" >&2
 WARN *Pyrefly selected `*` from PATH.* (glob)
 WARN *Pyrefly selected `*` from PATH.* (glob)
[0]
```

## Baseline actions use the baselines of all checked configs

When only one of two configs sets a baseline, `--update-baseline` writes that
baseline with the rows of that config's files.

```scrut {output_stream: stderr}
$ mkdir -p $TMPDIR/baseline_multi_one/a $TMPDIR/baseline_multi_one/b && \
> cd $TMPDIR/baseline_multi_one && \
> echo "x: str = 1" > a/x.py && echo "y: str = 1" > b/y.py && \
> touch a/pyrefly.toml && echo 'baseline = "baseline.json"' > b/pyrefly.toml && \
> $PYREFLY check a/x.py b/y.py --update-baseline --summary=none --output-format=omit-errors
 WARN *Pyrefly selected `*` from PATH.* (glob)
 WARN *Pyrefly selected `*` from PATH.* (glob)
[1]
```

```scrut {output_stream: stdout}
$ cd $TMPDIR/baseline_multi_one && cat */baseline.json 2>/dev/null | $JQ -c '[.errors[].path]'
["y.py"]
[0]
```

When the baseline file of one of two configs is missing, `--error-stale-baseline`
and `--prune-baseline` fail.

```scrut {output_stream: stderr}
$ mkdir -p $TMPDIR/baseline_multi_missing/a $TMPDIR/baseline_multi_missing/b && \
> cd $TMPDIR/baseline_multi_missing && \
> echo "x: str = 1" > a/x.py && echo "y: str = 1" > b/y.py && \
> echo 'baseline = "baseline.json"' > a/pyrefly.toml && cp a/pyrefly.toml b/pyrefly.toml && \
> echo '{"errors": [{"column": 10, "path": "a/x.py", "name": "bad-assignment", "concise_description": "test"}]}' > a/baseline.json && \
> $PYREFLY check a/x.py b/y.py --error-stale-baseline --summary=none --output-format=omit-errors
`--error-stale-baseline` requires an existing baseline file, but `*/b/baseline.json` does not exist (glob)
[1]
```

```scrut {output_stream: stderr}
$ cd $TMPDIR/baseline_multi_missing && \
> $PYREFLY check a/x.py b/y.py --prune-baseline --summary=none --output-format=omit-errors
`--prune-baseline` requires an existing baseline file, but `*/b/baseline.json` does not exist (glob)
[1]
```

Each config writes its baseline in its own `baseline-format`.

```scrut {output_stream: stdout}
$ mkdir -p $TMPDIR/baseline_multi_format/a $TMPDIR/baseline_multi_format/b && \
> cd $TMPDIR/baseline_multi_format && \
> echo "x: str = 1" > a/x.py && echo "y: str = 1" > b/y.py && \
> echo 'baseline = "baseline.json"' > a/pyrefly.toml && \
> printf 'baseline = "baseline.json"\nbaseline-format = "minimal"\n' > b/pyrefly.toml && \
> $PYREFLY check a/x.py b/y.py --update-baseline --summary=none --output-format=omit-errors
[1]
```

```scrut {output_stream: stdout}
$ cd $TMPDIR/baseline_multi_format && \
> $JQ -c '.errors[] | [.path, keys]' a/baseline.json b/baseline.json
["x.py",["column","concise_description","name","path","severity"]]
["y.py",["column","name","path"]]
[0]
```
