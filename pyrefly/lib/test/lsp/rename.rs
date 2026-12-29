/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::fs;
use std::ops::Range;
use std::path::Path;
use std::sync::Arc;

use dupe::Dupe;
use itertools::Itertools;
use pretty_assertions::assert_eq;
use pyrefly_build::handle::Handle;
use pyrefly_config::base::Preset;
use pyrefly_config::base::UntypedDefBehavior;
use pyrefly_python::module::TextRangeWithModule;
use pyrefly_python::module_name::ModuleName;
use pyrefly_python::module_path::ModulePath;
use ruff_text_size::TextRange;
use ruff_text_size::TextSize;
use tempfile::TempDir;

use crate::state::load::FileContents;
use crate::state::lsp::FindPreference;
use crate::state::lsp::ImportBehavior;
use crate::state::lsp::OverriddenMembers;
use crate::state::lsp::ReferenceOptions;
use crate::state::lsp::RenameRefusal;
use crate::state::require::Require;
use crate::state::state::State;
use crate::test::pydantic::util::pydantic_env;
use crate::test::util::TestEnv;
use crate::test::util::code_frame_of_source_at_range;
use crate::test::util::get_batched_lsp_operations_report;

/// Cached reference searches must honor cancellation without another validation run.
#[test]
fn canceled_reference_search_stops_scanning_candidates() {
    for cancel_before_search in [true, false] {
        let mut env = TestEnv::new().with_default_require_level(Require::Everything);
        env.add("main", "def target(): pass\ntarget()\n");
        env.add("usage", "from main import target\ntarget()\n");
        let (state, handle) = env.to_state();
        let handle = handle("main");
        let mut transaction = state.cancellable_transaction();
        let definition = transaction
            .as_ref()
            .find_definition(&handle, TextSize::new(4), FindPreference::default())
            .unwrap()
            .first()
            .clone();
        let cancellation = transaction.get_cancellation_handle();
        if cancel_before_search {
            cancellation.cancel();
        }
        let mut visited = 0;
        assert!(
            transaction
                .process_rdeps_with_definition(
                    *handle.sys_info(),
                    &TextRangeWithModule::new(definition.module, definition.definition_range),
                    |_, _, _| {
                        visited += 1;
                        cancellation.cancel();
                        Some(())
                    },
                )
                .is_err()
        );
        assert_eq!(visited, usize::from(!cancel_before_search));
    }
}

/// Reference searches and rename must not use disk contents after an editor removes an import.
#[test]
fn references_ignore_removed_imports_in_unsaved_files() {
    for options in [
        ReferenceOptions::all(false),
        ReferenceOptions::textual_only(true),
    ] {
        let root = TempDir::new().unwrap();
        let definition_path = root.path().join("definitions.py");
        let usage_path = root.path().join("usage.py");
        fs::write(&definition_path, "def target() -> None:\n    pass\n").unwrap();
        fs::write(&usage_path, "from definitions import target\ntarget()\n").unwrap();
        let mut env = TestEnv::new().with_default_require_level(Require::Everything);
        env.add_real_path("definitions", definition_path.clone());
        env.add_real_path("usage", usage_path.clone());
        let (state, handle) = env.to_state();
        let definition_handle = handle("definitions");
        let usage_handle = handle("usage").for_module(
            handle("usage").module(),
            ModulePath::memory(usage_path.clone()),
        );
        let mut transaction = state.transaction();
        transaction.set_memory(vec![(
            usage_path,
            Some(Arc::new(FileContents::from_source(
                "# No imports remain.\n".to_owned(),
            ))),
        )]);
        transaction.run(&[usage_handle], Require::Everything, None);
        let definition = transaction
            .find_definition(
                &definition_handle,
                TextSize::new(4),
                FindPreference::default(),
            )
            .unwrap()
            .first()
            .clone();
        let references = transaction
            .find_global_references_from_definition(
                *definition_handle.sys_info(),
                definition.metadata,
                TextRangeWithModule::new(definition.module, definition.definition_range),
                options,
            )
            .unwrap();
        assert_eq!(
            references
                .iter()
                .map(|(_, ranges)| ranges.len())
                .sum::<usize>(),
            usize::from(options.include_declaration),
        );
        assert!(references.iter().all(|(module, _)| {
            module.path() == &ModulePath::filesystem(definition_path.clone())
        }));
    }
}

/// Buffered definitions in import cycles must not restore references from their disk copies.
#[test]
fn references_ignore_deleted_calls_in_buffered_import_cycles() {
    for options in [
        ReferenceOptions::all(false),
        ReferenceOptions::textual_only(true),
    ] {
        let root = TempDir::new().unwrap();
        let definition_path = root.path().join("definitions.py");
        let usage_path = root.path().join("usage.py");
        let buffered_source = "from usage import marker\ndef target() -> None:\n    pass\n";
        fs::write(&definition_path, format!("{buffered_source}target()\n")).unwrap();
        fs::write(
            &usage_path,
            "from definitions import target\nmarker = 1\ntarget()\n",
        )
        .unwrap();
        let mut env = TestEnv::new().with_default_require_level(Require::Everything);
        env.add_real_path("definitions", definition_path.clone());
        env.add_real_path("usage", usage_path);
        let (state, handle) = env.to_state();
        let usage_handle = handle("usage");
        let memory_path = ModulePath::memory(definition_path.clone());
        let memory_handle =
            handle("definitions").for_module(handle("definitions").module(), memory_path.dupe());
        let mut transaction = state.transaction();
        transaction.set_memory(vec![(
            definition_path.clone(),
            Some(Arc::new(FileContents::from_source(
                buffered_source.to_owned(),
            ))),
        )]);
        transaction.run(&[memory_handle], Require::Everything, None);
        let definition = transaction
            .find_definition(&usage_handle, TextSize::new(24), FindPreference::default())
            .unwrap()
            .first()
            .clone();
        assert_eq!(
            definition.module.path(),
            &ModulePath::filesystem(definition_path.clone()),
        );
        let references = transaction
            .find_global_references_from_definition(
                *usage_handle.sys_info(),
                definition.metadata,
                TextRangeWithModule::new(definition.module, definition.definition_range),
                options,
            )
            .unwrap();
        assert_eq!(
            references
                .iter()
                .map(|(_, ranges)| ranges.len())
                .sum::<usize>(),
            2,
        );
        assert!(references.iter().all(|(module, _)| {
            module.path() != &ModulePath::filesystem(definition_path.clone())
        }));
        assert!(
            references
                .iter()
                .any(|(module, _)| module.path() == usage_handle.path())
        );
    }
}

/// A call through a base class in another file reaches an override in a file that is open in
/// the editor, although that file and its importers see different copies of the base class.
#[test]
fn overridden_method_references_from_unsaved_file() {
    let root = TempDir::new().unwrap();
    let shapes_path = root.path().join("shapes.py");
    let usage_path = root.path().join("usage.py");
    let shapes = "class Base:\n    def f(self) -> None: ...\n\nclass Child(Base):\n    def f(self) -> None: ...\n";
    fs::write(&shapes_path, shapes).unwrap();
    fs::write(
        &usage_path,
        "from shapes import Base\n\ndef g(x: Base) -> None:\n    x.f()\n",
    )
    .unwrap();
    let mut env = TestEnv::new().with_default_require_level(Require::Everything);
    env.add_real_path("shapes", shapes_path.clone());
    env.add_real_path("usage", usage_path.clone());
    let (state, handle) = env.to_state();
    let shapes_handle = handle("shapes").for_module(
        handle("shapes").module(),
        ModulePath::memory(shapes_path.clone()),
    );
    let mut transaction = state.transaction();
    transaction.set_memory(vec![(
        shapes_path,
        Some(Arc::new(FileContents::from_source(shapes.to_owned()))),
    )]);
    transaction.run(&[shapes_handle.dupe()], Require::Everything, None);
    let child_f = TextSize::new(shapes.rfind("f(").unwrap() as u32);
    let definition = transaction
        .find_definition(&shapes_handle, child_f, FindPreference::default())
        .unwrap()
        .first()
        .clone();
    let references = transaction
        .find_global_references_from_definition(
            *shapes_handle.sys_info(),
            definition.metadata,
            TextRangeWithModule::new(definition.module, definition.definition_range),
            ReferenceOptions {
                overridden_members: OverriddenMembers::IncludeReferences,
                ..ReferenceOptions::all(false)
            },
        )
        .unwrap();
    assert!(
        references
            .iter()
            .any(|(module, ranges)| module.path().as_path() == usage_path && !ranges.is_empty()),
        "{references:?}"
    );
}

/// A file under two import roots has a module name from each: with the project root and `pkg` on
/// the search path, `pkg/lib.py` is both `pkg.lib` and `lib`. Each name is a separate module with
/// its own importers, and a search finds the importers of both. A package is `pkg.__init__` too.
#[test]
fn test_references_through_each_module_name_of_a_file() {
    let root = TempDir::new().unwrap();
    fs::create_dir(root.path().join("pkg")).unwrap();
    let files = [
        ("pkg", "pkg/__init__.py", ""),
        ("pkg.lib", "pkg/lib.py", "def f(): pass\n"),
        ("lib", "pkg/lib.py", "def f(): pass\n"),
        ("pkg.__init__", "pkg/__init__.py", ""),
        ("long", "long.py", "from pkg.lib import f\nf()\n"),
        ("short", "short.py", "from lib import f\nf()\n"),
        ("init", "init.py", "import pkg.__init__\n"),
    ];
    let mut env = TestEnv::new().with_default_require_level(Require::Everything);
    for (module, file, code) in files {
        let path = root.path().join(file);
        fs::write(&path, code).unwrap();
        env.add_real_path(module, path);
    }
    let (state, handle) = env.to_state();
    let references_from = |module: &str, position: u32| {
        let handle = handle(module);
        let mut transaction = state.transaction();
        let definition = transaction
            .find_definition(&handle, TextSize::new(position), FindPreference::default())
            .unwrap()
            .first()
            .clone();
        transaction
            .find_global_references_from_definition(
                *handle.sys_info(),
                definition.metadata,
                TextRangeWithModule::new(definition.module, definition.definition_range),
                ReferenceOptions::all(true),
            )
            .unwrap()
            .into_iter()
            .flat_map(|(module, ranges)| {
                let path = module.path().as_path().strip_prefix(root.path()).unwrap();
                let path = path
                    .components()
                    .map(|c| c.as_os_str().to_str().unwrap())
                    .join("/");
                ranges.into_iter().map(move |range| {
                    format!("{path}:{}", module.to_lsp_position(range.start()).line + 1)
                })
            })
            .sorted()
            .join(", ")
    };
    assert_eq!(
        references_from("long", 22),
        "long.py:1, long.py:2, pkg/lib.py:1, short.py:1, short.py:2"
    );
    assert_eq!(
        references_from("short", 18),
        "long.py:1, long.py:2, pkg/lib.py:1, short.py:1, short.py:2"
    );
    // The references to the module itself, from `lib` in each import of it.
    assert_eq!(references_from("long", 9), "long.py:1, short.py:1");
    assert_eq!(references_from("short", 5), "long.py:1, short.py:1");
    // Both names in `import pkg.__init__` are the package.
    let package = "init.py:1, init.py:1, long.py:1";
    assert_eq!(references_from("long", 5), package);
    assert_eq!(references_from("init", 7), package);
    assert_eq!(references_from("init", 11), package);
}

/// Renames `name` from each whole-word occurrence of it in `files`, as `textDocument/rename`
/// does, and groups the occurrences by the edits that they make. Each file is a path relative to
/// the import root and its code. As in the editor, the file of the occurrence is checked and the
/// other files are only indexed. An occurrence is marked if prepare rename does not offer its
/// range, and a group shows each line that its rename changes, or why rename refuses it.
fn rename_from_each_occurrence(files: &[(&str, &str)], name: &str) -> String {
    rename_from_each_occurrence_in(TestEnv::new(), files, name)
}

/// Like `rename_from_each_occurrence`, with the configuration of `env`.
fn rename_from_each_occurrence_in(env: TestEnv, files: &[(&str, &str)], name: &str) -> String {
    let root = TempDir::new().unwrap();
    let mut env = env
        .with_site_package_paths(vec![root.path().join("site-packages")])
        .with_default_require_level(Require::Indexing)
        .with_run_require(Require::Indexing);
    let mut handles = Vec::new();
    for (file, _) in files {
        let path = root.path().join(file);
        let module = file.strip_prefix("site-packages/").unwrap_or(file);
        let module = module.split_once('.').unwrap().0.replace('/', ".");
        let module = module.strip_suffix(".__init__").unwrap_or(&module);
        handles.push(Handle::new(
            ModuleName::from_str(module),
            ModulePath::filesystem(path.clone()),
            env.sys_info(),
        ));
        env.add_real_path(module, path);
    }
    for (file, code) in files {
        let path = root.path().join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, code).unwrap();
    }
    let (state, _) = env.to_state();
    let relative_path = |path: &Path| {
        path.strip_prefix(root.path())
            .expect("a rename edits only files under the import root")
            .components()
            .map(|component| component.as_os_str().to_str().unwrap())
            .join("/")
    };
    let is_word = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
    let mut groups: Vec<(String, Vec<String>)> = Vec::new();
    for ((file, code), handle) in files.iter().zip(&handles) {
        let mut transaction = state.transaction();
        transaction.run(&[handle.dupe()], Require::Everything, None);
        for (position, _) in code.match_indices(name) {
            if is_word(code[..position].chars().next_back())
                || is_word(code[position + name.len()..].chars().next())
            {
                continue;
            }
            let line = code[..position].matches('\n').count() + 1;
            let column = position - code[..position].rfind('\n').map_or(0, |i| i + 1) + 1;
            let range = TextRange::at(
                TextSize::try_from(position).unwrap(),
                TextSize::try_from(name.len()).unwrap(),
            );
            let mut occurrence = format!("{file}:{line}:{column}");
            let prepared = transaction.prepare_rename(handle, range.start());
            let import_behavior = match prepared {
                Ok((prepared, import_behavior)) if prepared == range => import_behavior,
                _ => {
                    occurrence.push_str(" (prepare rename refused)");
                    ImportBehavior::StopAtRenamedImports
                }
            };
            let definitions = transaction.find_definition(
                handle,
                range.start(),
                FindPreference {
                    import_behavior,
                    resolve_call_dunders: false,
                    ..Default::default()
                },
            );
            let edits = match (definitions, prepared) {
                (Err(_), Ok(_) | Err(RenameRefusal::NotRenamable)) => "No definition\n".to_owned(),
                (_, Err(refusal)) => format!("{refusal}\n"),
                (Ok(definitions), Ok(_)) => {
                    let definition = definitions.first();
                    transaction
                        .find_global_references_from_definition(
                            *handle.sys_info(),
                            definition.metadata.clone(),
                            TextRangeWithModule::new(
                                definition.module.clone(),
                                definition.definition_range,
                            ),
                            ReferenceOptions {
                                alias_imports: true,
                                ..ReferenceOptions::textual_only(true)
                            },
                        )
                        .unwrap()
                        .into_iter()
                        .map(|(module, ranges)| {
                            let path = relative_path(module.path().as_path());
                            let mut code = module.contents().as_str().to_owned();
                            for range in ranges.into_iter().rev() {
                                // An empty range is the place for an alias in an import.
                                let text = if range.is_empty() {
                                    " as renamed"
                                } else {
                                    "renamed"
                                };
                                code.replace_range(Range::<usize>::from(range), text);
                            }
                            code.lines()
                                .zip(module.contents().lines())
                                .enumerate()
                                .filter(|(_, (renamed, original))| renamed != original)
                                .map(|(i, (renamed, _))| format!("{path}:{}: {renamed}\n", i + 1))
                                .collect::<String>()
                        })
                        .sorted()
                        .collect::<String>()
                }
            };
            match groups.iter_mut().find(|(group, _)| *group == edits) {
                Some((_, occurrences)) => occurrences.push(occurrence),
                None => groups.push((edits, vec![occurrence])),
            }
        }
    }
    groups
        .into_iter()
        .map(|(edits, occurrences)| format!("From {}:\n{edits}", occurrences.join(", ")))
        .join("\n")
}

/// Applies the reference edits used by rename to a source file `lib.py`, its stub `lib.pyi`, and a
/// consumer `consumer.py`. The rename starts at `position` in the file `start`, which is one of
/// them or `shadow/lib.py`: a copy of the source in a module that is also named `lib` but that
/// imports never resolve to.
fn rename_paired_symbol(
    source: &str,
    stub: &str,
    consumer: &str,
    start: &str,
    position: usize,
) -> Vec<(String, String)> {
    replace_paired_references(
        source,
        stub,
        consumer,
        start,
        position,
        ReferenceOptions::textual_only(true),
    )
}

/// Replaces every reference that `options` finds with `renamed`, in the same files as
/// `rename_paired_symbol`. Rename and find references share this lookup and differ in `options`.
fn replace_paired_references(
    source: &str,
    stub: &str,
    consumer: &str,
    start: &str,
    position: usize,
    options: ReferenceOptions,
) -> Vec<(String, String)> {
    let root = TempDir::new().unwrap();
    let mut env = TestEnv::new().enable_infer_param_types_from_docstring();
    for (name, file, code) in [
        ("lib", "lib.py", source),
        ("lib", "lib.pyi", stub),
        ("consumer", "consumer.py", consumer),
    ] {
        let path = root.path().join(file);
        fs::write(&path, code).unwrap();
        env.add_real_path(name, path);
    }
    fs::create_dir(root.path().join("shadow")).unwrap();
    fs::write(root.path().join("shadow").join("lib.py"), source).unwrap();
    let (state, handle) = env.to_state();
    let module_handle = handle(if start == "consumer.py" {
        "consumer"
    } else {
        "lib"
    });
    let source_handle = Handle::new(
        module_handle.module(),
        ModulePath::filesystem(root.path().join(start)),
        *module_handle.sys_info(),
    );
    let mut transaction = state.transaction();
    transaction.run(&[source_handle.dupe()], Require::Everything, None);
    let definitions = transaction
        .find_definition(
            &source_handle,
            TextSize::try_from(position).unwrap(),
            FindPreference {
                import_behavior: ImportBehavior::StopAtRenamedImports,
                resolve_call_dunders: false,
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(definitions.len(), 1);
    let definition = definitions.first();
    let references = transaction
        .find_global_references_from_definition(
            *source_handle.sys_info(),
            definition.metadata.clone(),
            TextRangeWithModule::new(definition.module.clone(), definition.definition_range),
            options,
        )
        .unwrap();
    let mut result = Vec::new();
    for (module, ranges) in references {
        let mut code = module.contents().as_str().to_owned();
        for range in ranges.into_iter().rev() {
            code.replace_range(Range::<usize>::from(range), "renamed");
        }
        let relative_path = module
            .path()
            .as_path()
            .strip_prefix(root.path())
            .unwrap()
            .components()
            .map(|component| component.as_os_str().to_str().unwrap())
            .join("/");
        result.push((relative_path, code));
    }
    result.sort();
    result
}

/// Rename must give the same edits from every occurrence of a symbol or a parameter that a source
/// file and its stub both declare.
#[test]
fn test_rename_paired_symbol_from_every_occurrence() {
    assert_eq!(
        rename_from_each_occurrence(
            &[
                ("lib.py", "def item() -> int:\n    return 1\n"),
                ("lib.pyi", "def item() -> int: ...\n"),
                (
                    "consumer.py",
                    "from lib import item\nimport lib\nitem()\nlib.item()\n"
                )
            ],
            "item"
        ),
        r#"From lib.py:1:5, lib.pyi:1:5, consumer.py:1:17, consumer.py:3:1, consumer.py:4:5:
consumer.py:1: from lib import renamed
consumer.py:3: renamed()
consumer.py:4: lib.renamed()
lib.py:1: def renamed() -> int:
lib.pyi:1: def renamed() -> int: ...
"#,
    );
    assert_eq!(
        rename_from_each_occurrence(
            &[
                ("lib.py", "class Item:\n    pass\n"),
                ("lib.pyi", "class Item: ...\n"),
                (
                    "consumer.py",
                    "from lib import Item\nimport lib\nx: Item = Item()\ny: lib.Item = lib.Item()\n"
                )
            ],
            "Item"
        ),
        r#"From lib.py:1:7, lib.pyi:1:7, consumer.py:1:17, consumer.py:3:4, consumer.py:3:11, consumer.py:4:8, consumer.py:4:19:
consumer.py:1: from lib import renamed
consumer.py:3: x: renamed = renamed()
consumer.py:4: y: lib.renamed = lib.renamed()
lib.py:1: class renamed:
lib.pyi:1: class renamed: ...
"#,
    );
    assert_eq!(
        rename_from_each_occurrence(
            &[
                (
                    "lib.py",
                    "class Item:\n    def copy(self) -> \"Item\":\n        return Item()\n"
                ),
                (
                    "lib.pyi",
                    "class Item:\n    def copy(self) -> object: ...\n"
                ),
                ("consumer.py", "from lib import Item\nx: Item = Item()\n")
            ],
            "Item"
        ),
        r#"From lib.py:1:7, lib.py:2:24, lib.py:3:16, lib.pyi:1:7, consumer.py:1:17, consumer.py:2:4, consumer.py:2:11:
consumer.py:1: from lib import renamed
consumer.py:2: x: renamed = renamed()
lib.py:1: class renamed:
lib.py:2:     def copy(self) -> "renamed":
lib.py:3:         return renamed()
lib.pyi:1: class renamed:
"#,
    );
    assert_eq!(
        rename_from_each_occurrence(
            &[
                ("lib.py", "item = 1\n"),
                ("lib.pyi", "item: int\n"),
                (
                    "consumer.py",
                    "from lib import item\nimport lib\nx = item\ny = lib.item\n"
                )
            ],
            "item"
        ),
        r#"From lib.py:1:1, lib.pyi:1:1, consumer.py:1:17, consumer.py:3:5, consumer.py:4:9:
consumer.py:1: from lib import renamed
consumer.py:3: x = renamed
consumer.py:4: y = lib.renamed
lib.py:1: renamed = 1
lib.pyi:1: renamed: int
"#,
    );
    assert_eq!(
        rename_from_each_occurrence(
            &[
                ("lib.py", "item: int = 1\n"),
                ("lib.pyi", "item: int\n"),
                (
                    "consumer.py",
                    "from lib import item\nimport lib\nx = item\ny = lib.item\n"
                )
            ],
            "item"
        ),
        r#"From lib.py:1:1, lib.pyi:1:1, consumer.py:1:17, consumer.py:3:5, consumer.py:4:9:
consumer.py:1: from lib import renamed
consumer.py:3: x = renamed
consumer.py:4: y = lib.renamed
lib.py:1: renamed: int = 1
lib.pyi:1: renamed: int
"#,
    );
    assert_eq!(
        rename_from_each_occurrence(
            &[
                (
                    "lib.py",
                    "class Item:\n    def item(self) -> int:\n        return 1\n"
                ),
                ("lib.pyi", "class Item:\n    def item(self) -> int: ...\n"),
                (
                    "consumer.py",
                    "from lib import Item\nimport lib\nItem().item()\nlib.Item().item()\n"
                )
            ],
            "item"
        ),
        r#"From lib.py:2:9, lib.pyi:2:9, consumer.py:3:8, consumer.py:4:12:
consumer.py:3: Item().renamed()
consumer.py:4: lib.Item().renamed()
lib.py:2:     def renamed(self) -> int:
lib.pyi:2:     def renamed(self) -> int: ...
"#,
    );
    assert_eq!(
        rename_from_each_occurrence(
            &[
                ("lib.py", "class Item:\n    item: int = 1\n"),
                ("lib.pyi", "class Item:\n    item: int\n"),
                (
                    "consumer.py",
                    "from lib import Item\nimport lib\nx = Item.item\ny = lib.Item.item\n"
                )
            ],
            "item"
        ),
        r#"From lib.py:2:5, lib.pyi:2:5, consumer.py:3:10, consumer.py:4:14:
consumer.py:3: x = Item.renamed
consumer.py:4: y = lib.Item.renamed
lib.py:2:     renamed: int = 1
lib.pyi:2:     renamed: int
"#,
    );
    assert_eq!(
        rename_from_each_occurrence(
            &[
                ("lib.py", "class Outer:\n    class Item:\n        pass\n"),
                ("lib.pyi", "class Outer:\n    class Item: ...\n"),
                (
                    "consumer.py",
                    "from lib import Outer\nimport lib\nx: Outer.Item = lib.Outer.Item()\n"
                )
            ],
            "Item"
        ),
        r#"From lib.py:2:11, lib.pyi:2:11, consumer.py:3:10, consumer.py:3:27:
consumer.py:3: x: Outer.renamed = lib.Outer.renamed()
lib.py:2:     class renamed:
lib.pyi:2:     class renamed: ...
"#,
    );
    assert_eq!(
        rename_from_each_occurrence(
            &[
                ("lib.py", "def f(x):\n    return x\n"),
                ("lib.pyi", "def f(x: int) -> None: ...\n"),
                ("consumer.py", "from lib import f\nf(x=1)\n")
            ],
            "x"
        ),
        r#"From lib.py:1:7, lib.py:2:12, lib.pyi:1:7, consumer.py:2:3:
consumer.py:2: f(renamed=1)
lib.py:1: def f(renamed):
lib.py:2:     return renamed
lib.pyi:1: def f(renamed: int) -> None: ...
"#,
    );
    assert_eq!(
        rename_from_each_occurrence(
            &[
                (
                    "lib.py",
                    "class C:\n    def m(self, x):\n        return x\n"
                ),
                (
                    "lib.pyi",
                    "class C:\n    def m(self, x: int) -> None: ...\n"
                ),
                ("consumer.py", "from lib import C\nC().m(x=1)\n")
            ],
            "x"
        ),
        r#"From lib.py:2:17, lib.py:3:16, lib.pyi:2:17, consumer.py:2:7:
consumer.py:2: C().m(renamed=1)
lib.py:2:     def m(self, renamed):
lib.py:3:         return renamed
lib.pyi:2:     def m(self, renamed: int) -> None: ...
"#,
    );
    // The first stub overload does not declare `x`, so the stub declaration of `x` is in the
    // second overload.
    assert_eq!(
        rename_from_each_occurrence(
            &[
                ("lib.py", "def f(x=None):\n    return x\n"),
                (
                    "lib.pyi",
                    "from typing import overload\n@overload\ndef f() -> None: ...\n@overload\ndef f(x: int) -> None: ...\n"
                ),
                ("consumer.py", "from lib import f\nf(x=1)\n")
            ],
            "x"
        ),
        r#"From lib.py:1:7, lib.py:2:12, lib.pyi:5:7, consumer.py:2:3:
consumer.py:2: f(renamed=1)
lib.py:1: def f(renamed=None):
lib.py:2:     return renamed
lib.pyi:5: def f(renamed: int) -> None: ...
"#,
    );
}

/// A stub declaration is paired with the source only if the source maps back to the same symbol:
/// a parameter in a later signature of an `@overload` chain is paired, but a parameter in a branch
/// that the checker does not analyze, or the receiver of a property setter, is not.
#[test]
fn test_rename_paired_parameter_only_with_same_symbol() {
    assert_eq!(
        rename_from_each_occurrence(
            &[
                ("lib.py", "def f(x=None):\n    return x\n"),
                (
                    "lib.pyi",
                    "from typing import overload\n@overload\ndef f(x: int) -> None: ...\n@overload\ndef f(x: str) -> None: ...\n"
                ),
                ("consumer.py", "from lib import f\nf(x=1)\n")
            ],
            "x"
        ),
        r#"From lib.py:1:7, lib.py:2:12, lib.pyi:3:7, lib.pyi:5:7, consumer.py:2:3:
consumer.py:2: f(renamed=1)
lib.py:1: def f(renamed=None):
lib.py:2:     return renamed
lib.pyi:3: def f(renamed: int) -> None: ...
lib.pyi:5: def f(renamed: str) -> None: ...
"#,
    );
    assert_eq!(
        rename_from_each_occurrence(
            &[
                ("lib.py", "def f(x):\n    return x\n"),
                (
                    "lib.pyi",
                    "import sys\nif sys.version_info >= (3, 10):\n    def f(x: int) -> None: ...\nelse:\n    def f(x: int) -> None: ...\n"
                ),
                ("consumer.py", "from lib import f\nf(x=1)\n")
            ],
            "x"
        ),
        r#"From lib.py:1:7, lib.py:2:12, lib.pyi:3:11, consumer.py:2:3:
consumer.py:2: f(renamed=1)
lib.py:1: def f(renamed):
lib.py:2:     return renamed
lib.pyi:3:     def f(renamed: int) -> None: ...

From lib.pyi:5:11:
lib.pyi:5:     def f(renamed: int) -> None: ...
"#,
    );
    assert_eq!(
        rename_from_each_occurrence(
            &[
                (
                    "lib.py",
                    "class C:\n    @property\n    def p(self) -> int:\n        return 1\n    @p.setter\n    def p(self, value: int) -> None:\n        pass\n"
                ),
                (
                    "lib.pyi",
                    "class C:\n    @property\n    def p(self) -> int: ...\n    @p.setter\n    def p(self, value: int) -> None: ...\n"
                ),
            ],
            "self"
        ),
        r#"From lib.py:3:11, lib.pyi:3:11:
lib.py:3:     def p(renamed) -> int:
lib.pyi:3:     def p(renamed) -> int: ...

From lib.py:6:11:
lib.py:6:     def p(renamed, value: int) -> None:

From lib.pyi:5:11:
lib.pyi:5:     def p(renamed, value: int) -> None: ...
"#,
    );
}

/// Rename may not edit a source in site-packages, so a rename from its stub in the project or from
/// a consumer edits only the project files, and a rename from the source is refused.
#[test]
fn test_rename_paired_symbol_with_third_party_source() {
    assert_eq!(
        rename_from_each_occurrence(
            &[
                ("site-packages/lib.py", "def item():\n    return 1\n"),
                ("lib.pyi", "def item() -> int: ...\n"),
                ("consumer.py", "from lib import item\nitem()\n")
            ],
            "item"
        ),
        r#"From site-packages/lib.py:1:5 (prepare rename refused):
Third-party symbols cannot be renamed

From lib.pyi:1:5, consumer.py:1:17, consumer.py:2:1:
consumer.py:1: from lib import renamed
consumer.py:2: renamed()
lib.pyi:1: def renamed() -> int: ...
"#,
    );
}

/// Find references from every occurrence of a symbol or a parameter that a source file and its stub
/// both declare lists the source declaration.
#[test]
fn test_references_paired_symbol_from_every_occurrence() {
    let find_references = ReferenceOptions {
        include_interface_declaration: false,
        overridden_members: OverriddenMembers::IncludeReferences,
        ..ReferenceOptions::all(true)
    };
    for (source, stub, consumer, name) in [
        (
            "def item() -> int:\n    return 1\n",
            "def item() -> int: ...\n",
            "from lib import item\nitem()\n",
            "item",
        ),
        (
            "def f(x):\n    return x\n",
            "def f(x: int) -> None: ...\n",
            "from lib import f\nf(x=1)\n",
            "x",
        ),
    ] {
        let expected = vec![
            ("consumer.py".to_owned(), consumer.replace(name, "renamed")),
            ("lib.py".to_owned(), source.replace(name, "renamed")),
        ];
        for (start, code) in [
            ("lib.py", source),
            ("lib.pyi", stub),
            ("consumer.py", consumer),
        ] {
            for (position, _) in code.match_indices(name) {
                assert_eq!(
                    replace_paired_references(
                        source,
                        stub,
                        consumer,
                        start,
                        position,
                        find_references
                    ),
                    expected,
                    "{start} at {position}",
                );
            }
        }
    }
}

#[test]
fn test_references_repeated_live_conditional_stub() {
    let source = "class C:\n    def f(self) -> int:\n        return 1\n";
    let stub = "import sys\nclass C:\n    if sys.version_info >= (3, 8):\n        def f(self) -> int: ...\n    if sys.version_info >= (3, 10):\n        def f(self) -> int: ...\n";
    let consumer = "from lib import C\nC().f()\n";
    for options in [
        ReferenceOptions::textual_only(true),
        ReferenceOptions::all(true),
    ] {
        let references = replace_paired_references(
            source,
            stub,
            consumer,
            "lib.py",
            source.find("f(").unwrap(),
            options,
        );
        assert_eq!(
            references.iter().find(|(path, _)| path == "consumer.py"),
            Some(&(
                "consumer.py".to_owned(),
                consumer.replace(".f()", ".renamed()"),
            )),
        );
        assert_eq!(
            references.iter().find(|(path, _)| path == "lib.py"),
            Some(&(
                "lib.py".to_owned(),
                source.replace("def f(", "def renamed("),
            )),
        );
    }
}

#[test]
fn test_references_ignore_docstring_types_in_other_modules() {
    let source = "class Item:\n    pass\n";
    let stub = "class Item: ...\n";
    for (consumer, expected) in [
        (
            "from lib import Item\n\n\ndef f(x):\n    \"\"\"\n    :type x: Item\n    \"\"\"\n",
            "from lib import renamed\n\n\ndef f(x):\n    \"\"\"\n    :type x: Item\n    \"\"\"\n",
        ),
        (
            "import lib\n\ny: lib.Item\n\n\ndef f(x):\n    \"\"\"\n    :type x: lib.Item\n    \"\"\"\n",
            "import lib\n\ny: lib.renamed\n\n\ndef f(x):\n    \"\"\"\n    :type x: lib.Item\n    \"\"\"\n",
        ),
    ] {
        for options in [
            ReferenceOptions::textual_only(true),
            ReferenceOptions::all(true),
        ] {
            let references = replace_paired_references(
                source,
                stub,
                consumer,
                "lib.py",
                source.find("Item").unwrap(),
                options,
            );
            assert_eq!(
                references.iter().find(|(path, _)| path == "consumer.py"),
                Some(&("consumer.py".to_owned(), expected.to_owned())),
            );
        }
    }
}

/// A docstring type in the defining module is left alone, like one in any other module.
#[test]
fn test_references_ignore_docstring_types_in_the_same_module() {
    let source = "class Item:\n    pass\n\n\ndef f(x):\n    \"\"\"\n    :type x: Item\n    \"\"\"\n\n\ny: Item\n";
    let expected = "class renamed:\n    pass\n\n\ndef f(x):\n    \"\"\"\n    :type x: Item\n    \"\"\"\n\n\ny: renamed\n";
    for options in [
        ReferenceOptions::textual_only(true),
        ReferenceOptions::all(true),
    ] {
        let references = replace_paired_references(
            source,
            "class Item: ...\n",
            "x = 1\n",
            "lib.py",
            source.find("Item").unwrap(),
            options,
        );
        assert_eq!(
            references.iter().find(|(path, _)| path == "lib.py"),
            Some(&("lib.py".to_owned(), expected.to_owned())),
        );
    }
}

#[test]
fn test_rename_local_symbols_does_not_change_stub_or_consumers() {
    for (body, position) in [
        (
            "def wrapper(item: int) -> int:\n    return item\n",
            "item: int",
        ),
        (
            "def wrapper() -> int:\n    item = 1\n    return item\n",
            "item =",
        ),
        (
            "def wrapper() -> int:\n    def item() -> int:\n        return 1\n    return item()\n",
            "item()",
        ),
    ] {
        for class_scope in [false, true] {
            let (source, stub, consumer) = if class_scope {
                (
                    format!(
                        "class Item:\n    def item(self) -> int:\n        return 1\n{}",
                        body.replacen("wrapper(", "wrapper(self, ", 1)
                            .lines()
                            .map(|line| format!("    {line}\n"))
                            .collect::<String>()
                    ),
                    "class Item:\n    def item(self) -> int: ...\n",
                    "from lib import Item\nItem().item()\n",
                )
            } else {
                (
                    format!("def item() -> int:\n    return 1\n{body}"),
                    "def item() -> int: ...\n",
                    "from lib import item\nitem()\n",
                )
            };
            let wrapper_start = source.find("def wrapper").unwrap();
            let start = wrapper_start + source[wrapper_start..].find(position).unwrap();
            let mut expected = source[..start].to_owned();
            expected.push_str(&source[start..].replace("item", "renamed"));
            assert_eq!(
                rename_paired_symbol(&source, stub, consumer, "lib.py", start),
                vec![("lib.py".to_owned(), expected)],
            );
        }
    }
}

#[test]
fn test_rename_shadowed_source_does_not_change_stub_or_consumers() {
    let source = "def item() -> int:\n    return 1\n";
    let stub = "def item() -> int: ...\n";
    let consumer = "from lib import item\nitem()\n";
    // Imports of `lib` resolve to `lib.pyi`, which describes `lib.py` rather than
    // `shadow/lib.py`, so the stub and its consumers are not renamed.
    assert_eq!(
        rename_paired_symbol(
            source,
            stub,
            consumer,
            "shadow/lib.py",
            source.find("item").unwrap()
        ),
        vec![(
            "shadow/lib.py".to_owned(),
            source.replace("item", "renamed")
        )],
    );
}

fn get_test_report(state: &State, handle: &Handle, position: TextSize) -> String {
    let transaction = state.transaction();
    // Mirror the reference-collection half of `textDocument/rename`: only ranges whose text
    // is the symbol being renamed, since every returned range is rewritten in place.
    let ranges =
        transaction.find_local_references(handle, position, ReferenceOptions::textual_only(true));
    let module_info = transaction.get_module_info(handle).unwrap();
    format!(
        "Rename locations:\n{}",
        ranges
            .into_iter()
            .map(|range| code_frame_of_source_at_range(module_info.contents(), range))
            .join("\n")
    )
}

#[test]
fn test_prepare_rename_identifier_without_answers() {
    let source = "value = 1\nvalue\n";
    let (state, handle) = TestEnv::one("main", source)
        .with_run_require(Require::Exports)
        .to_state();
    let handle = handle("main");
    let mut transaction = state.transaction();
    transaction.set_evict_answers_after_scip_hook(true);
    transaction.run(&[handle.dupe()], Require::Everything, None);
    assert!(transaction.get_ast(&handle).is_some());
    assert!(transaction.get_answers(&handle).is_none());
    for start in [
        source.find("value").unwrap(),
        source.rfind("value").unwrap(),
    ] {
        let range = TextRange::at(TextSize::try_from(start).unwrap(), TextSize::of("value"));
        assert_eq!(
            transaction.prepare_rename(&handle, range.start()),
            Ok((range, ImportBehavior::StopAtRenamedImports)),
        );
    }
}

#[test]
fn test_prepare_rename_ordinary_alias_of_bundled_symbol() {
    let source = "from math import sin as alias\nalias(0)\n";
    let (state, handle) = TestEnv::one("main", source).to_state();
    let handle = handle("main");
    for start in [
        source.find("alias").unwrap(),
        source.rfind("alias").unwrap(),
    ] {
        let range = TextRange::at(TextSize::try_from(start).unwrap(), TextSize::of("alias"));
        assert_eq!(
            state.transaction().prepare_rename(&handle, range.start()),
            Ok((range, ImportBehavior::StopAtRenamedImports)),
        );
        assert_eq!(
            rename_local_symbol(source, start),
            source.replace("alias", "renamed"),
        );
    }
}

#[test]
fn prepare_rename_symbol_literals() {
    let code = r#"
foo = 1
__all__ = ["foo"]
#            ^

class C:
    __slots__ = ("bar",)
#                  ^

    def __init__(self) -> None:
        self.bar = 1
"#;
    let report = get_batched_lsp_operations_report(&[("main", code)], |state, handle, position| {
        let transaction = state.transaction();
        match transaction.prepare_rename(handle, position) {
            Ok((range, _)) => {
                let module = transaction.get_module_info(handle).unwrap();
                format!(
                    "Rename range:\n{}",
                    code_frame_of_source_at_range(module.contents(), range)
                )
            }
            Err(_) => "Rename range: None".to_owned(),
        }
    });
    assert_eq!(
        r#"
# main.py
3 | __all__ = ["foo"]
                 ^
Rename range:
3 | __all__ = ["foo"]
                ^^^

7 |     __slots__ = ("bar",)
                       ^
Rename range:
7 |     __slots__ = ("bar",)
                      ^^^
"#
        .trim(),
        report.trim(),
    );
}

#[test]
fn test_prepare_rename_dunder_all_entries() {
    for name in ["foo", "café", "变量"] {
        let source = format!(
            "{name} = 1\n__all__ = [\"{name}\", r'{name}', \"\"\"{name}\"\"\"]\n__all__.append(\"{name}\")\n__all__.extend([\"{name}\"])\n__all__.remove(\"{name}\")\n"
        );
        let (state, handle) = TestEnv::one("main", &source).to_state();
        let handle = handle("main");
        let transaction = state.transaction();
        for (start, text) in source.match_indices(name).skip(1) {
            let range = TextRange::at(TextSize::try_from(start).unwrap(), TextSize::of(text));
            for position in [range.start(), range.end()] {
                assert_eq!(
                    transaction.prepare_rename(&handle, position),
                    Ok((range, ImportBehavior::StopAtRenamedImports))
                );
            }
            assert_eq!(
                rename_local_symbol(&source, start),
                source.replace(name, "renamed"),
            );
        }
    }
}

#[test]
fn test_prepare_rename_dunder_all_rejects_invalid_targets() {
    for (source, literal) in [
        ("foo = 1\n__all__ = [\"foo\"]\ntext = \"foo\"\n", "\"foo\""),
        ("__all__ = [\"missing\"]\n", "\"missing\""),
        ("foo = 1\n__all__ = [\"f\" \"oo\"]\n", "\"f\""),
    ] {
        let (state, handle) = TestEnv::one("main", source).to_state();
        let handle = handle("main");
        let position = TextSize::try_from(source.rfind(literal).unwrap() + 1).unwrap();
        assert_eq!(
            state.transaction().prepare_rename(&handle, position),
            Err(RenameRefusal::NotRenamable)
        );
    }
}

#[test]
fn test_prepare_rename_dunder_all_import_alias() {
    let source = "from math import sin as alias\n__all__ = [\"alias\"]\nalias(0.0)\n";
    let (state, handle) = TestEnv::one("main", source).to_state();
    let handle = handle("main");
    let position = source.find("\"alias\"").unwrap() + 1;
    let range = TextRange::at(TextSize::try_from(position).unwrap(), TextSize::of("alias"));
    assert_eq!(
        state.transaction().prepare_rename(&handle, range.start()),
        Ok((range, ImportBehavior::StopAtRenamedImports)),
    );
    assert_eq!(
        rename_local_symbol(source, position),
        source.replace("alias", "renamed"),
    );
}

#[test]
fn test_rename_dunder_all_updates_source_stub_and_consumers() {
    let source = "foo = 1\n__all__ = ['foo']\n";
    let stub = "foo: int\n__all__ = ['foo']\n";
    let consumer = "from lib import foo\n__all__ = ['foo']\nfoo\n";
    let position = source.find("'foo'").unwrap() + 1;
    assert_eq!(
        rename_paired_symbol(source, stub, consumer, "lib.py", position),
        vec![
            ("consumer.py".to_owned(), consumer.replace("foo", "renamed")),
            ("lib.py".to_owned(), source.replace("foo", "renamed")),
            ("lib.pyi".to_owned(), stub.replace("foo", "renamed")),
        ],
    );
}

#[test]
fn test_prepare_rename_dunder_slots_entries() {
    for name in ["foo", "café", "变量"] {
        for assignment in [
            format!("__slots__ = \"{name}\""),
            format!("__slots__ = ('{name}',)"),
            format!("__slots__ = [r'{name}']"),
            format!("__slots__ = {{'{name}': 'Documentation.'}}"),
            format!("__slots__: tuple[str, ...] = (\"\"\"{name}\"\"\",)"),
        ] {
            let source = format!(
                "class C:\n    {assignment}\n    {name}: int\n    def __init__(self) -> None:\n        self.{name} = 1\n\nC().{name}\n"
            );
            let (state, handle) = TestEnv::one("main", &source).to_state();
            let handle = handle("main");
            let start = source.find(name).unwrap();
            let range = TextRange::at(TextSize::try_from(start).unwrap(), TextSize::of(name));
            for position in [range.start(), range.end()] {
                assert_eq!(
                    state.transaction().prepare_rename(&handle, position),
                    Ok((range, ImportBehavior::StopAtRenamedImports))
                );
            }
            assert_eq!(
                rename_local_symbol(&source, start),
                source.replace(name, "renamed"),
            );
        }
    }
}

#[test]
fn test_prepare_rename_dunder_slots_rejects_invalid_targets() {
    for (source, literal) in [
        ("class C:\n    __slots__ = ('missing',)\n", "'missing'"),
        (
            "class C:\n    foo: int\n    names = __slots__ = ('foo',)\n",
            "'foo'",
        ),
        ("class C:\n    foo: int\n    text = 'foo'\n", "'foo'"),
        (
            "class C:\n    foo: int\n    __slots__ = {'foo': 'foo'}\n",
            "'foo'",
        ),
        (
            "class C:\n    foo: int\n    def method(self):\n        __slots__ = ('foo',)\n",
            "'foo'",
        ),
        (
            "class C:\n    foo: int\n    __slots__ = ('f' 'oo',)\n",
            "'f'",
        ),
        ("class C:\n    __slots__ = ('__str__',)\n", "'__str__'"),
    ] {
        let (state, handle) = TestEnv::one("main", source).to_state();
        let handle = handle("main");
        let position = TextSize::try_from(source.rfind(literal).unwrap() + 1).unwrap();
        assert_eq!(
            state.transaction().prepare_rename(&handle, position),
            Err(RenameRefusal::NotRenamable)
        );
    }
}

#[test]
fn test_rename_dunder_slots_respects_class_identity() {
    let source = "class C:\n    __slots__ = {'foo': 'foo'}\n    foo: int\n    class Nested:\n        __slots__ = ('foo',)\n        foo: str\n\nclass Other:\n    __slots__ = ('foo',)\n    foo: str\n\nC().foo\nC.Nested().foo\nOther().foo\n";
    let position = source.find("'foo'").unwrap() + 1;
    let expected = source
        .replacen("'foo'", "'renamed'", 1)
        .replace("foo: int", "renamed: int")
        .replace("C().foo", "C().renamed");
    assert_eq!(rename_local_symbol(source, position), expected);
}

#[test]
fn test_rename_dunder_slots_updates_source_stub_and_consumers() {
    let source = "class C:\n    __slots__ = ('foo',)\n    foo: int\n    def __init__(self) -> None:\n        self.foo = 1\n";
    let stub = "class C:\n    __slots__ = ('foo',)\n    foo: int\n";
    let consumer = "from lib import C\nC().foo\n";
    let position = source.find("'foo'").unwrap() + 1;
    assert_eq!(
        rename_paired_symbol(source, stub, consumer, "lib.py", position),
        vec![
            ("consumer.py".to_owned(), consumer.replace("foo", "renamed")),
            ("lib.py".to_owned(), source.replace("foo", "renamed")),
            ("lib.pyi".to_owned(), stub.replace("foo", "renamed")),
        ],
    );
}

#[test]
fn test_rename_parameter_updates_keyword_arguments() {
    let code = r#"
def greet(name, message):
    """Greet someone with a message."""
    print(f"{message}, {name}!")
    return name

def another_func():
    result = greet(name="Alice", message="Hello")
#                  ^
    return result
"#;
    let report = get_batched_lsp_operations_report(&[("main", code)], get_test_report);
    assert_eq!(
        r#"
# main.py
8 |     result = greet(name="Alice", message="Hello")
                       ^
Rename locations:
2 | def greet(name, message):
              ^^^^
4 |     print(f"{message}, {name}!")
                            ^^^^
5 |     return name
               ^^^^
8 |     result = greet(name="Alice", message="Hello")
                       ^^^^
"#
        .trim(),
        report.trim(),
    );
}

#[test]
fn test_rename_dataclass_field_updates_keyword_arguments() {
    let model = r#"
from dataclasses import dataclass
@dataclass
class Region:
    trigger: str

region = Region(trigger='Hlt1')
print(region.trigger)
region.trigger = 'Hlt2'
"#;
    let unrelated = r#"
@dataclass
class Other:
    trigger: str
other = Other(trigger='other')
print(other.trigger)

class Explicit:
    trigger: str
    def __init__(self, trigger: str):
        self.trigger = trigger
Explicit(trigger='explicit')

def function(trigger: str):
    return trigger
function(trigger='function')
"#;
    let source = format!("{model}{unrelated}");
    for (position, _) in model.match_indices("trigger") {
        assert_eq!(
            rename_local_symbol(&source, position),
            format!("{}{unrelated}", model.replace("trigger", "renamed")),
        );
    }
}

#[test]
fn test_rename_member_does_not_change_aliased_constructor_keyword() {
    for (member, call, target) in [
        (
            "    @property\n    def x(self) -> int: return self._x",
            "C(x=1)",
            "def x",
        ),
        (
            "    x: int = model_field(alias=\"y\")",
            "C(x=1, y=2)",
            "    x: int",
        ),
    ] {
        let source = format!(
            r#"
from typing import Any, dataclass_transform
def model_field(*, alias: str | None = None) -> Any: ...
@dataclass_transform(field_specifiers=(model_field,))
def model(cls): return cls
@model
class C:
    _x: int = model_field(alias="x")
{member}
{call}
print({call}.x)
"#
        );
        let expected = source
            .replace("def x(", "def renamed(")
            .replace("    x: int", "    renamed: int")
            .replace(".x)", ".renamed)");
        for position in [
            source.find(target).unwrap() + 4,
            source.rfind(".x").unwrap() + 1,
        ] {
            assert_eq!(rename_local_symbol(&source, position), expected);
        }
    }
}

#[test]
fn test_rename_property_does_not_change_attrs_constructor_keyword() {
    let source = r#"
import attrs
@attrs.define
class C:
    _x: int
    @property
    def x(self) -> int: return self._x
C(x=1)
print(C(x=1).x)
"#;
    let path = std::env::var("ATTRS_TEST_PATH").unwrap();
    let mut env = TestEnv::new_with_site_package_paths(&[&path]);
    env.add("main", source);
    let (state, handle) = env.to_state();
    let handle = handle("main");
    let expected = source
        .replace("def x(", "def renamed(")
        .replace(".x)", ".renamed)");
    for position in [
        source.find("x(self)").unwrap(),
        source.rfind(".x").unwrap() + 1,
    ] {
        let ranges = state.transaction().find_local_references(
            &handle,
            TextSize::try_from(position).unwrap(),
            ReferenceOptions::textual_only(true),
        );
        let mut renamed = source.to_owned();
        for range in ranges.into_iter().rev() {
            renamed.replace_range(Range::<usize>::from(range), "renamed");
        }
        assert_eq!(renamed, expected);
    }
}

#[test]
fn test_rename_model_field_updates_other_files() {
    for (env, declaration) in [
        (
            TestEnv::new(),
            "from dataclasses import dataclass\n@dataclass\nclass Region:\n    trigger: str\n",
        ),
        (
            pydantic_env(),
            "from pydantic import BaseModel\nclass Region(BaseModel):\n    trigger: str\n",
        ),
    ] {
        let source = format!(
            "{declaration}\nregion = Region(trigger='Hlt1')\nprint(region.trigger)\nregion.trigger = 'Hlt2'\n"
        );
        let consumer = "from model import Region\n\nregion = Region(trigger='Hlt1')\nprint(region.trigger)\nregion.trigger = 'Hlt2'\n";
        let root = TempDir::new().unwrap();
        let mut env = env
            .with_default_require_level(Require::Indexing)
            .with_run_require(Require::Indexing);
        for (name, code) in [("model", source.as_str()), ("consumer", consumer)] {
            let path = root.path().join(format!("{name}.py"));
            fs::write(&path, code).unwrap();
            env.add_real_path(name, path);
        }
        let (state, handle) = env.to_state();
        let consumer_handle = handle("consumer");
        for (name, code) in [("model", source.as_str()), ("consumer", consumer)] {
            let handle = handle(name);
            let mut transaction = state.transaction();
            transaction.run(&[handle.dupe()], Require::Everything, None);
            for (position, _) in code.match_indices("trigger") {
                let definition = transaction
                    .find_definition(
                        &handle,
                        TextSize::try_from(position).unwrap(),
                        FindPreference::default(),
                    )
                    .unwrap()
                    .first()
                    .clone();
                let references = transaction
                    .find_global_references_from_definition(
                        *handle.sys_info(),
                        definition.metadata,
                        TextRangeWithModule::new(definition.module, definition.definition_range),
                        ReferenceOptions::textual_only(true),
                    )
                    .unwrap();
                let mut renamed = Vec::new();
                for (module, ranges) in references {
                    let mut code = module.contents().as_str().to_owned();
                    for range in ranges.into_iter().rev() {
                        code.replace_range(Range::<usize>::from(range), "renamed");
                    }
                    renamed.push((module.name().to_string(), code));
                }
                renamed.sort();
                assert_eq!(
                    renamed,
                    vec![
                        (
                            "consumer".to_owned(),
                            consumer.replace("trigger", "renamed")
                        ),
                        ("model".to_owned(), source.replace("trigger", "renamed")),
                    ],
                );
                if name == "model" {
                    assert!(transaction.get_ast(&consumer_handle).is_none());
                    assert!(transaction.get_answers(&consumer_handle).is_none());
                }
            }
        }
    }
}

#[test]
fn test_rename_parameter_only_updates_correct_function() {
    let code = r#"
def func1(name, message):
    """First function with name parameter."""
    print(f"{message}, {name}!")
    return name

def func2(name, value):
    """Second function with same name parameter."""
    print(f"Value: {value}, Name: {name}")
    return name

def caller():
    result1 = func1(name="Alice", message="Hello")
#                   ^
    result2 = func2(name="Bob", value=42)
    return result1, result2
"#;
    let report = get_batched_lsp_operations_report(&[("main", code)], get_test_report);
    assert_eq!(
        r#"
# main.py
13 |     result1 = func1(name="Alice", message="Hello")
                         ^
Rename locations:
2 | def func1(name, message):
              ^^^^
4 |     print(f"{message}, {name}!")
                            ^^^^
5 |     return name
               ^^^^
13 |     result1 = func1(name="Alice", message="Hello")
                         ^^^^
"#
        .trim(),
        report.trim(),
    );
}

#[test]
fn test_rename_function_parameter_updates_call_sites() {
    let code = r#"
def greet(name, message):
#         ^
    """Greet someone with a message."""
    print(f"{message}, {name}!")
    return name

def caller():
    result1 = greet(name="Alice", message="Hello")
    result2 = greet(message="Hi", name="Bob")
    result3 = greet(name="Charlie", message="Hey")
    return result1, result2, result3
"#;
    let report = get_batched_lsp_operations_report(&[("main", code)], get_test_report);
    assert_eq!(
        r#"
# main.py
2 | def greet(name, message):
              ^
Rename locations:
2 | def greet(name, message):
              ^^^^
5 |     print(f"{message}, {name}!")
                            ^^^^
6 |     return name
               ^^^^
9 |     result1 = greet(name="Alice", message="Hello")
                        ^^^^
10 |     result2 = greet(message="Hi", name="Bob")
                                       ^^^^
11 |     result3 = greet(name="Charlie", message="Hey")
                         ^^^^
"#
        .trim(),
        report.trim(),
    );
}

/// Rename of an overload parameter makes the same edits from every occurrence: the parameter in
/// each overload, the implementation and its body, and keyword arguments in every module.
#[test]
fn test_rename_overload_parameter() {
    let function = r#"from typing import overload
@overload
def f(x: int) -> int: ...
@overload
def f(x: str) -> str: ...
def f(x): return x
f(x=1)
"#;
    assert_eq!(
        rename_from_each_occurrence(
            &[
                ("lib.py", function),
                ("main.py", "from lib import f\nf(x=1)\n")
            ],
            "x"
        ),
        r#"From lib.py:3:7, lib.py:5:7, lib.py:6:7, lib.py:6:18, lib.py:7:3, main.py:2:3:
lib.py:3: def f(renamed: int) -> int: ...
lib.py:5: def f(renamed: str) -> str: ...
lib.py:6: def f(renamed): return renamed
lib.py:7: f(renamed=1)
main.py:2: f(renamed=1)
"#,
    );
    let method = r#"from typing import overload
class C:
    @overload
    def m(self, x: int) -> int: ...
    @overload
    def m(self, x: str) -> str: ...
    def m(self, x): return x
C().m(x=1)
"#;
    assert_eq!(
        rename_from_each_occurrence(
            &[
                ("lib.py", method),
                ("main.py", "from lib import C\nC().m(x=1)\n")
            ],
            "x"
        ),
        r#"From lib.py:4:17, lib.py:6:17, lib.py:7:17, lib.py:7:28, lib.py:8:7, main.py:2:7:
lib.py:4:     def m(self, renamed: int) -> int: ...
lib.py:6:     def m(self, renamed: str) -> str: ...
lib.py:7:     def m(self, renamed): return renamed
lib.py:8: C().m(renamed=1)
main.py:2: C().m(renamed=1)
"#,
    );
}

/// The keyword in `main.py` resolves to `x` in the second overload, since the first overload does
/// not declare `x`.
#[test]
fn test_rename_overload_parameter_missing_from_first_overload() {
    let function = r#"from typing import overload
@overload
def f() -> None: ...
@overload
def f(x: int) -> int: ...
def f(x: int | None = None) -> int | None: return x
"#;
    assert_eq!(
        rename_from_each_occurrence(
            &[
                ("lib.py", function),
                ("main.py", "from lib import f\nf(x=1)\n")
            ],
            "x"
        ),
        r#"From lib.py:5:7, lib.py:6:7, lib.py:6:51, main.py:2:3:
lib.py:5: def f(renamed: int) -> int: ...
lib.py:6: def f(renamed: int | None = None) -> int | None: return renamed
main.py:2: f(renamed=1)
"#,
    );
}

/// An `@overload` chain in an `except` handler resolves a keyword argument like a chain at module
/// level.
#[test]
fn test_rename_overload_parameter_in_except_handler() {
    let code = r#"from typing import overload
try:
    pass
except ImportError:
    @overload
    def f() -> None: ...
    @overload
    def f(x: int) -> int: ...
    def f(x: int | None = None) -> int | None: return x
"#;
    assert_eq!(
        rename_from_each_occurrence(
            &[("lib.py", code), ("main.py", "from lib import f\nf(x=1)\n")],
            "x"
        ),
        r#"From lib.py:8:11, lib.py:9:11, lib.py:9:55, main.py:2:3:
lib.py:8:     def f(renamed: int) -> int: ...
lib.py:9:     def f(renamed: int | None = None) -> int | None: return renamed
main.py:2: f(renamed=1)
"#,
    );
}

/// A function after the implementation of an `@overload` chain does not continue the chain, so a
/// keyword that only that function declares is not a parameter of the chain.
#[test]
fn test_rename_keyword_parameter_after_overload_chain() {
    let code = r#"from typing import overload
@overload
def f() -> None: ...
@overload
def f(y: int) -> int: ...
def f(y: int | None = None) -> int | None: return y
def f(x: int) -> int: return x
"#;
    assert_eq!(
        rename_from_each_occurrence(
            &[("lib.py", code), ("main.py", "from lib import f\nf(x=1)\n")],
            "x"
        ),
        r#"From lib.py:7:7, lib.py:7:30:
lib.py:7: def f(renamed: int) -> int: return renamed

From main.py:2:3 (prepare rename refused):
No definition
"#,
    );
}

/// Rename of an overloaded function or method makes the same edits from every occurrence: the
/// name in each overload, the implementation, the calls, and the imports in every module.
#[test]
fn test_rename_overloaded_function() {
    let function = r#"from typing import overload
@overload
def g(x: int) -> int: ...
@overload
def g(x: str) -> str: ...
def g(x):
    return x
g(1)
"#;
    assert_eq!(
        rename_from_each_occurrence(
            &[
                ("lib.py", function),
                ("main.py", "from lib import g\ng(1)\n")
            ],
            "g"
        ),
        r#"From lib.py:3:5, lib.py:5:5, lib.py:6:5, lib.py:8:1, main.py:1:17, main.py:2:1:
lib.py:3: def renamed(x: int) -> int: ...
lib.py:5: def renamed(x: str) -> str: ...
lib.py:6: def renamed(x):
lib.py:8: renamed(1)
main.py:1: from lib import renamed
main.py:2: renamed(1)
"#,
    );
    let method = r#"from typing import overload
class C:
    @overload
    def m(self, x: int) -> int: ...
    @overload
    def m(self, x: str) -> str: ...
    def m(self, x): return x
C().m(1)
"#;
    assert_eq!(
        rename_from_each_occurrence(
            &[
                ("lib.py", method),
                ("main.py", "from lib import C\nC().m(1)\n")
            ],
            "m"
        ),
        r#"From lib.py:4:9, lib.py:6:9, lib.py:7:9, lib.py:8:5, main.py:2:5:
lib.py:4:     def renamed(self, x: int) -> int: ...
lib.py:6:     def renamed(self, x: str) -> str: ...
lib.py:7:     def renamed(self, x): return x
lib.py:8: C().renamed(1)
main.py:2: C().renamed(1)
"#,
    );
}

/// The handlers of a `singledispatch` function share a name but not an overload chain, so each
/// keeps its own parameters.
#[test]
fn test_rename_singledispatch_handler_parameter() {
    let code = r#"from functools import singledispatch
@singledispatch
def f(arg: object) -> None: ...
@f.register
def _(arg: int) -> None: ...
@f.register
def _(arg: str) -> None: ...
"#;
    assert_eq!(
        rename_from_each_occurrence(&[("main.py", code)], "arg"),
        r#"From main.py:3:7:
main.py:3: def f(renamed: object) -> None: ...

From main.py:5:7:
main.py:5: def _(renamed: int) -> None: ...

From main.py:7:7:
main.py:7: def _(renamed: str) -> None: ...
"#,
    );
}

/// A property getter and its setter share a name but not an overload chain, so each keeps its
/// own `self`.
#[test]
fn test_rename_property_accessor_parameter() {
    let code = r#"class C:
    @property
    def x(self) -> int: return 0
    @x.setter
    def x(self, value: int) -> None: ...
"#;
    assert_eq!(
        rename_from_each_occurrence(&[("main.py", code)], "self"),
        r#"From main.py:3:11:
main.py:3:     def x(renamed) -> int: return 0

From main.py:5:11:
main.py:5:     def x(renamed, value: int) -> None: ...
"#,
    );
}

/// A lambda parameter is not a parameter of the function that contains the lambda.
#[test]
fn test_rename_lambda_parameter_inside_function() {
    assert_eq!(
        rename_from_each_occurrence(
            &[("main.py", "def f(x):\n    g = lambda x: x\n    return x\n")],
            "x"
        ),
        r#"From main.py:1:7, main.py:3:12:
main.py:1: def f(renamed):
main.py:3:     return renamed

From main.py:2:16, main.py:2:19:
main.py:2:     g = lambda renamed: renamed
"#,
    );
}

/// Find-references reports `Foo()` as a reference to `Foo.__init__`, but that range spells the
/// class name. Rename must skip it, or renaming `__init__` would rewrite the constructor call.
#[test]
fn test_rename_dunder_init_skips_constructor_call_sites() {
    let code = r#"
class Foo:
    def __init__(self): ...
    #   ^

Foo()
Foo().__init__()
"#;
    let report = get_batched_lsp_operations_report(&[("main", code)], get_test_report);
    assert_eq!(
        r#"
# main.py
3 |     def __init__(self): ...
            ^
Rename locations:
3 |     def __init__(self): ...
            ^^^^^^^^
7 | Foo().__init__()
          ^^^^^^^^
"#
        .trim(),
        report.trim(),
    );
}

fn rename_local_symbol(source: &str, position: usize) -> String {
    let (state, handle) = TestEnv::one("main", source).to_state();
    let handle = handle("main");
    let mut transaction = state.transaction();
    transaction.run(&[handle.dupe()], Require::Everything, None);
    let ranges = transaction.find_local_references(
        &handle,
        TextSize::try_from(position).unwrap(),
        ReferenceOptions::textual_only(true),
    );
    let mut renamed = source.to_owned();
    for range in ranges.into_iter().rev() {
        renamed.replace_range(Range::<usize>::from(range), "renamed");
    }
    renamed
}

#[test]
fn test_rename_reassigned_class_field() {
    let source = "class C:\n    value = 1\n    value = 2\n\nprint(C.value)\n";
    for (position, _) in source.match_indices("value") {
        assert_eq!(
            source.replace("value", "renamed"),
            rename_local_symbol(source, position)
        );
    }
}

#[test]
fn test_rename_reassigned_export() {
    let consumers = [
        ("a.py", "from lib import value\nprint(value)\n"),
        ("b.py", "from lib import value as alias\nprint(alias)\n"),
        ("c.py", "import lib\nprint(lib.value)\n"),
    ];
    assert_eq!(
        rename_from_each_occurrence(
            &[
                [("lib.py", "value = 1\nvalue = 2\n")].as_slice(),
                &consumers
            ]
            .concat(),
            "value"
        ),
        r#"From lib.py:1:1, lib.py:2:1, a.py:1:17, a.py:2:7, b.py:1:17, c.py:2:11:
a.py:1: from lib import renamed
a.py:2: print(renamed)
b.py:1: from lib import renamed as alias
c.py:2: print(lib.renamed)
lib.py:1: renamed = 1
lib.py:2: renamed = 2
"#,
    );
    assert_eq!(
        rename_from_each_occurrence(
            &[
                [(
                    "lib.py",
                    "flag = True\nif flag:\n    value = 1\nelse:\n    value = 2\n"
                )]
                .as_slice(),
                &consumers
            ]
            .concat(),
            "value"
        ),
        r#"From lib.py:3:5, lib.py:5:5, a.py:1:17, a.py:2:7, b.py:1:17, c.py:2:11:
a.py:1: from lib import renamed
a.py:2: print(renamed)
b.py:1: from lib import renamed as alias
c.py:2: print(lib.renamed)
lib.py:3:     renamed = 1
lib.py:5:     renamed = 2
"#,
    );
}

#[test]
fn test_rename_module_attribute_updates_module_uses() {
    let lib = "def target(): pass\nx = target()\ndef g():\n    return target()\n";
    assert_eq!(
        rename_from_each_occurrence(
            &[("lib.py", lib), ("main.py", "import lib\nlib.target()\n")],
            "target"
        ),
        r#"From lib.py:1:5, lib.py:2:5, lib.py:4:12, main.py:2:5:
lib.py:1: def renamed(): pass
lib.py:2: x = renamed()
lib.py:4:     return renamed()
main.py:2: lib.renamed()
"#,
    );
    assert_eq!(
        rename_from_each_occurrence(
            &[
                ("lib.py", lib),
                ("main.py", "import lib as L\nL.target()\n")
            ],
            "target"
        ),
        r#"From lib.py:1:5, lib.py:2:5, lib.py:4:12, main.py:2:3:
lib.py:1: def renamed(): pass
lib.py:2: x = renamed()
lib.py:4:     return renamed()
main.py:2: L.renamed()
"#,
    );
    assert_eq!(
        rename_from_each_occurrence(
            &[
                ("pkg/__init__.py", ""),
                ("pkg/mod.py", lib),
                ("main.py", "from pkg import mod\nmod.target()\n")
            ],
            "target"
        ),
        r#"From pkg/mod.py:1:5, pkg/mod.py:2:5, pkg/mod.py:4:12, main.py:2:5:
main.py:2: mod.renamed()
pkg/mod.py:1: def renamed(): pass
pkg/mod.py:2: x = renamed()
pkg/mod.py:4:     return renamed()
"#,
    );
}

/// A local variable in `lib` with the name of the module attribute is another symbol.
#[test]
fn test_rename_module_attribute_keeps_shadowing_local() {
    let lib = "def target(): pass\ndef g():\n    target = 1\n    return target\n";
    assert_eq!(
        rename_from_each_occurrence(
            &[("lib.py", lib), ("main.py", "import lib\nlib.target()\n")],
            "target"
        ),
        r#"From lib.py:1:5, main.py:2:5:
lib.py:1: def renamed(): pass
main.py:2: lib.renamed()

From lib.py:3:5, lib.py:4:12:
lib.py:3:     renamed = 1
lib.py:4:     return renamed
"#,
    );
}

/// Find references from a module attribute, from the module that imports it.
#[test]
fn test_references_from_module_attribute() {
    let root = TempDir::new().unwrap();
    let lib = "def target(): pass\nx = target()\n";
    let main = "import lib\nlib.target()\n";
    let mut env = TestEnv::new().with_default_require_level(Require::Everything);
    for (module, code) in [("lib", lib), ("main", main)] {
        let path = root.path().join(format!("{module}.py"));
        fs::write(&path, code).unwrap();
        env.add_real_path(module, path);
    }
    let (state, handle) = env.to_state();
    let main_handle = handle("main");
    let mut transaction = state.transaction();
    let definition = transaction
        .find_definition(
            &main_handle,
            TextSize::try_from(main.rfind("target").unwrap()).unwrap(),
            FindPreference::default(),
        )
        .unwrap()
        .first()
        .clone();
    let references = transaction
        .find_global_references_from_definition(
            *main_handle.sys_info(),
            definition.metadata,
            TextRangeWithModule::new(definition.module, definition.definition_range),
            ReferenceOptions::all(true),
        )
        .unwrap();
    let mut lines = references
        .iter()
        .flat_map(|(module, ranges)| {
            ranges.iter().map(|range| {
                let line = module
                    .code_at(TextRange::up_to(range.start()))
                    .matches('\n')
                    .count()
                    + 1;
                format!("{}:{line}", module.name())
            })
        })
        .collect::<Vec<_>>();
    lines.sort();
    assert_eq!(lines, ["lib:1", "lib:2", "main:2"]);
}

#[test]
fn test_rename_reassigned_later_annotation() {
    let source = "value = 1\nvalue: int = 2\nprint(value)\n";
    for (position, _) in source.match_indices("value") {
        assert_eq!(
            source.replace("value", "renamed"),
            rename_local_symbol(source, position)
        );
    }
}

#[test]
fn test_rename_reassigned_class_field_without_declaration() {
    let source = "class C:\n    value = 1\n    value = 2\n\nprint(C.value)\n";
    let (state, handle) = TestEnv::one("main", source).to_state();
    let handle = handle("main");
    let position = TextSize::try_from(source.match_indices("value").nth(1).unwrap().0).unwrap();
    let mut transaction = state.transaction();
    transaction.run(&[handle.dupe()], Require::Everything, None);
    let references =
        transaction.find_local_references(&handle, position, ReferenceOptions::textual_only(false));
    let mut renamed = source.to_owned();
    for range in references.into_iter().rev() {
        renamed.replace_range(Range::<usize>::from(range), "renamed");
    }
    assert_eq!(
        source
            .replacen("value", "renamed", 1)
            .replace("C.value", "C.renamed"),
        renamed
    );
}

#[test]
fn test_rename_variable_across_branches() {
    let source = r#"
def consume(val: object, wgt: object) -> None: ...

def f(has_weights: bool, arr_out: list[list[float]]) -> None:
    if has_weights:
        arr_val = arr_out[0]
        arr_wgt = arr_out[1]
    else:
        arr_val = arr_out
        arr_wgt = None

    consume(arr_val, arr_wgt)
"#;
    for name in ["arr_val", "arr_wgt"] {
        for (position, _) in source.match_indices(name) {
            assert_eq!(
                rename_local_symbol(source, position),
                source.replace(name, "renamed"),
            );
        }
    }
}

// Bug: rename should rename `helper` in both suites. The binder does not bind the inactive suite,
// so renaming from it renames only the definition there, or nothing for an assignment, and
// renaming from elsewhere misses it.
#[test]
fn test_rename_inactive_suite_definition() {
    let consumer = "from lib import helper\nprint(helper)\n";
    let lib = "import sys\nif sys.platform == \"win32\":\n    def helper(): pass\nelse:\n    def helper(): pass\nprint(helper)\n";
    assert_eq!(
        rename_from_each_occurrence(&[("lib.py", lib), ("main.py", consumer)], "helper"),
        r#"From lib.py:3:9:
lib.py:3:     def renamed(): pass

From lib.py:5:9, lib.py:6:7, main.py:1:17, main.py:2:7:
lib.py:5:     def renamed(): pass
lib.py:6: print(renamed)
main.py:1: from lib import renamed
main.py:2: print(renamed)
"#,
    );
    let lib = "import sys\nif sys.platform == \"win32\":\n    helper = 1\nelse:\n    helper = 2\nprint(helper)\n";
    assert_eq!(
        rename_from_each_occurrence(&[("lib.py", lib), ("main.py", consumer)], "helper"),
        r#"From lib.py:3:5 (prepare rename refused):
No definition

From lib.py:5:5, lib.py:6:7, main.py:1:17, main.py:2:7:
lib.py:5:     renamed = 2
lib.py:6: print(renamed)
main.py:1: from lib import renamed
main.py:2: print(renamed)
"#,
    );
    let lib = "import sys\nclass C:\n    if sys.platform == \"win32\":\n        helper = 1\n    else:\n        helper = 2\nprint(C.helper)\n";
    assert_eq!(
        rename_from_each_occurrence(
            &[
                ("lib.py", lib),
                ("main.py", "from lib import C\nprint(C.helper)\n")
            ],
            "helper"
        ),
        r#"From lib.py:4:9 (prepare rename refused):
No definition

From lib.py:6:9, lib.py:7:9, main.py:2:9:
lib.py:6:         renamed = 2
lib.py:7: print(C.renamed)
main.py:2: print(C.renamed)
"#,
    );
    // A walrus target in a comprehension binds the name in the scope of the suite.
    let lib = "import sys\nif sys.platform == \"win32\":\n    xs = [helper := x for x in []]\nelse:\n    helper = 2\nprint(helper)\n";
    assert_eq!(
        rename_from_each_occurrence(&[("lib.py", lib), ("main.py", consumer)], "helper"),
        r#"From lib.py:3:11 (prepare rename refused):
No definition

From lib.py:5:5, lib.py:6:7, main.py:1:17, main.py:2:7:
lib.py:5:     renamed = 2
lib.py:6: print(renamed)
main.py:1: from lib import renamed
main.py:2: print(renamed)
"#,
    );
}

/// An inactive suite binds names in its own scope, not in nested scopes such as a comprehension,
/// and also through imports, `except` clauses and match captures.
// Bug: the names in the inactive suite are not renamed with the module's `helper`.
#[test]
fn test_rename_inactive_suite_respects_scope() {
    let source = r#"import sys
helper = 0
def f():
    if sys.platform == "win32":
        helper = 1
        print(helper)
    else:
        helper = 2
    print(helper)
if sys.platform == "win32":
    from os import sep as helper
    try:
        pass
    except Exception as helper:
        pass
    match 1:
        case helper:
            pass
    xs = [helper for helper in []]
print(helper)
"#;
    assert_eq!(
        rename_from_each_occurrence(&[("main.py", source)], "helper"),
        r#"From main.py:2:1, main.py:20:7:
main.py:2: renamed = 0
main.py:20: print(renamed)

From main.py:5:9 (prepare rename refused), main.py:6:15 (prepare rename refused), main.py:11:27 (prepare rename refused), main.py:19:11 (prepare rename refused), main.py:19:22 (prepare rename refused):
No definition

From main.py:8:9, main.py:9:11:
main.py:8:         renamed = 2
main.py:9:     print(renamed)

From main.py:14:25:
main.py:14:     except Exception as renamed:

From main.py:17:14:
main.py:17:         case renamed:
"#,
    );
}

// Bug: an `else` suite after a branch whose test is statically true is inactive too, but it is not
// renamed with the active suite.
#[test]
fn test_rename_inactive_suite_after_active_branch() {
    let consumer = "from lib import helper\nprint(helper)\n";
    let lib = "import sys\nif sys.platform != \"win32\":\n    def helper(): pass\nelse:\n    def helper(): pass\nprint(helper)\n";
    assert_eq!(
        rename_from_each_occurrence(&[("lib.py", lib), ("main.py", consumer)], "helper"),
        r#"From lib.py:3:9, lib.py:6:7, main.py:1:17, main.py:2:7:
lib.py:3:     def renamed(): pass
lib.py:6: print(renamed)
main.py:1: from lib import renamed
main.py:2: print(renamed)

From lib.py:5:9:
lib.py:5:     def renamed(): pass
"#,
    );
    let lib = "from typing import TYPE_CHECKING\nif TYPE_CHECKING:\n    def helper() -> None: ...\nelse:\n    def helper(): pass\nprint(helper)\n";
    assert_eq!(
        rename_from_each_occurrence(&[("lib.py", lib), ("main.py", consumer)], "helper"),
        r#"From lib.py:3:9, lib.py:6:7, main.py:1:17, main.py:2:7:
lib.py:3:     def renamed() -> None: ...
lib.py:6: print(renamed)
main.py:1: from lib import renamed
main.py:2: print(renamed)

From lib.py:5:9:
lib.py:5:     def renamed(): pass
"#,
    );
}

// Bug: the reads in the inactive suites find no definition, so rename skips them.
/// An inactive suite reads names from enclosing scopes, and from the parts of a nested function,
/// class or comprehension that run in its own scope.
#[test]
fn test_rename_inactive_suite_reads() {
    let source = r#"import sys
helper = 0
def f():
    if sys.platform == "win32":
        print(helper)
if sys.platform == "win32":
    @helper
    def g(x: helper = helper) -> helper: ...
    class C(helper): ...
    xs = [y for y in helper]
"#;
    assert_eq!(
        rename_from_each_occurrence(&[("main.py", source)], "helper"),
        r#"From main.py:2:1:
main.py:2: renamed = 0

From main.py:5:15 (prepare rename refused), main.py:7:6 (prepare rename refused), main.py:8:14 (prepare rename refused), main.py:8:23 (prepare rename refused), main.py:8:34 (prepare rename refused), main.py:9:13 (prepare rename refused), main.py:10:22 (prepare rename refused):
No definition
"#,
    );
}

// Bug: the read of `x` in the inactive suite finds no definition, so rename skips it.
#[test]
fn test_rename_parameter_read_in_inactive_suite() {
    let source = "import sys\ndef f(x):\n    if sys.platform == \"win32\":\n        print(x)\n    return x\n";
    assert_eq!(
        rename_from_each_occurrence(&[("main.py", source)], "x"),
        r#"From main.py:2:7, main.py:5:12:
main.py:2: def f(renamed):
main.py:5:     return renamed

From main.py:4:15 (prepare rename refused):
No definition
"#,
    );
}

#[test]
fn test_rename_reassigned_import_respects_definition() {
    for (import, renamed_import, name) in [
        ("from dep import value", "from dep import value", "value"),
        (
            "from dep import value as alias",
            "from dep import value as renamed",
            "alias",
        ),
    ] {
        let prefix = format!("{import}\nprint({name})\n");
        let local = format!("{name} = 1\n__all__ = ['{name}']\nprint({name})\n");
        let source = format!("{prefix}{local}");
        let expected_prefix = if name == "alias" {
            format!("{renamed_import}\nprint(renamed)\n")
        } else {
            prefix.clone()
        };
        let mut env = TestEnv::new();
        env.add("dep", "value = 42\n");
        env.add("main", &source);
        let (state, handle) = env.to_state();
        let handle = handle("main");
        let mut transaction = state.transaction();
        transaction.run(&[handle.dupe()], Require::Everything, None);
        for (position, _) in local.match_indices(name) {
            let ranges = transaction.find_local_references(
                &handle,
                TextSize::try_from(prefix.len() + position).unwrap(),
                ReferenceOptions::textual_only(true),
            );
            let mut renamed = source.clone();
            for range in ranges.into_iter().rev() {
                renamed.replace_range(Range::<usize>::from(range), "renamed");
            }
            assert_eq!(
                renamed,
                format!("{expected_prefix}{}", local.replace(name, "renamed")),
            );
        }
    }
}

#[test]
fn test_rename_reassigned_variable_respects_scope() {
    let unrelated = "value = 0\ndef other(value: int) -> int:\n    return value\n";
    let shadow = "    def shadow(value: int) -> int:\n        return value\n    [value for value in range(3)]\n";
    for body in [
        "    if flag:\n        value = 1\n    else:\n        value = 2\n",
        "    if flag:\n        if flag:\n            value = 1\n        else:\n            value = 2\n    else:\n        value = 3\n",
        "    value = 0\n    while flag:\n        value = value + 1\n",
        "    value = 0\n    for value in range(3):\n        print(value)\n",
        "    value: int = 0\n    if flag:\n        value = 1\n",
        "    value = 0\n    print(value)\n    value = 1\n",
    ] {
        let header = format!("{unrelated}def f(flag: bool) -> None:\n");
        let target = format!("{body}    print(value)\n    def capture():\n        return value\n");
        let source = format!("{header}{target}{shadow}");
        let expected = format!("{header}{}{shadow}", target.replace("value", "renamed"));
        for (position, _) in target.match_indices("value") {
            assert_eq!(
                rename_local_symbol(&source, header.len() + position),
                expected,
            );
        }
    }
}

#[test]
fn test_rename_setattr_inferred_field() {
    for setter in [
        "setattr",
        "object.__setattr__",
        "builtins.setattr",
        "builtins.object.__setattr__",
    ] {
        for name in ["x", "café", "变量"] {
            let source = format!(
                "import builtins\nclass A:\n    def __init__(self) -> None:\n        {setter}(self, \"{name}\", 1)\n\nA().{name}\n"
            );
            assert_eq!(
                rename_local_symbol(&source, source.rfind(name).unwrap()),
                source.replace(name, "renamed"),
            );
        }
    }
}

#[test]
fn test_rename_setattr_literal_references() {
    for declared in [false, true] {
        let declaration = if declared { "    x: int = 0\n" } else { "" };
        let source = format!(
            "class A:\n{declaration}    def __init__(self) -> None:\n        setattr(self, \"x\", 1)\n        object.__setattr__(self, \"x\", 2)\n        self.x\n        unrelated = \"x\"\n\nclass Other:\n    def __init__(self) -> None:\n        setattr(self, \"x\", 1)\n\nA().x\n"
        );
        let first_literal = source.find("\"x\"").unwrap() + 1;
        let second_literal = source.find("\"x\", 2)").unwrap() + 1;
        let use_position = source.rfind("A().x").unwrap() + 4;
        let expected = source
            .replacen("x: int", "renamed: int", 1)
            .replacen("\"x\"", "\"renamed\"", 2)
            .replace("self.x", "self.renamed")
            .replace("A().x", "A().renamed");
        for position in [use_position, first_literal, second_literal] {
            assert_eq!(rename_local_symbol(&source, position), expected);
        }
    }
}

#[test]
fn test_prepare_rename_setattr_literal() {
    let source = "class A:\n    def __init__(self) -> None:\n        setattr(self, \"x\", 1)\n";
    let (state, handle) = TestEnv::one("main", source).to_state();
    let handle = handle("main");
    let mut transaction = state.transaction();
    transaction.run(&[handle.dupe()], Require::Everything, None);
    let position = TextSize::try_from(source.find("\"x\"").unwrap() + 1).unwrap();
    let range = TextRange::at(position, TextSize::new(1));
    for position in [range.start(), range.end()] {
        assert_eq!(
            transaction.prepare_rename(&handle, position),
            Ok((range, ImportBehavior::StopAtRenamedImports))
        );
    }
}

#[test]
fn test_rename_setattr_paired_field() {
    let source = "class A:\n    x: int = 0\n    def __init__(self) -> None:\n        setattr(self, \"x\", 1)\n";
    let stub = "class A:\n    x: int\n";
    let consumer = "from lib import A\nA().x\n";
    assert_eq!(
        rename_paired_symbol(source, stub, consumer, "lib.py", source.find("x:").unwrap()),
        vec![
            ("consumer.py".to_owned(), consumer.replace(".x", ".renamed")),
            ("lib.py".to_owned(), source.replace("x", "renamed")),
            ("lib.pyi".to_owned(), stub.replace("x: int", "renamed: int")),
        ],
    );
}

#[test]
fn test_rename_legacy_type_parameters_updates_constructor_names() {
    let code = r#"
from typing import Callable, ParamSpec, TypeVar, TypeVarTuple

T = TypeVar("T")
P = ParamSpec(name="P")
Ts = TypeVarTuple("Ts")
unrelated = "T"

def f(value: T) -> T:
#            ^
    return value

def g(func: Callable[P, None]) -> None:
#                    ^
    pass

def h(value: tuple[*Ts]) -> None:
#                   ^
    pass
"#;
    let report = get_batched_lsp_operations_report(&[("main", code)], get_test_report);
    assert_eq!(
        r#"
# main.py
9 | def f(value: T) -> T:
                 ^
Rename locations:
4 | T = TypeVar("T")
    ^
4 | T = TypeVar("T")
                 ^
9 | def f(value: T) -> T:
                 ^
9 | def f(value: T) -> T:
                       ^

13 | def g(func: Callable[P, None]) -> None:
                          ^
Rename locations:
5 | P = ParamSpec(name="P")
    ^
5 | P = ParamSpec(name="P")
                        ^
13 | def g(func: Callable[P, None]) -> None:
                          ^

17 | def h(value: tuple[*Ts]) -> None:
                         ^
Rename locations:
6 | Ts = TypeVarTuple("Ts")
    ^^
6 | Ts = TypeVarTuple("Ts")
                       ^^
17 | def h(value: tuple[*Ts]) -> None:
                         ^^
"#
        .trim(),
        report.trim(),
    );
}

#[test]
fn test_rename_from_inside_quoted_annotation() {
    let code = r#"
from typing import TYPE_CHECKING

if TYPE_CHECKING:
    from lib import Helper

class Model: ...

def make(helper: "Helper") -> "list[Model]":
#                                   ^
    return [Model()]
x: "Helper | None" = None
#   ^
"#;
    let report = get_batched_lsp_operations_report(
        &[("main", code), ("lib", "class Helper: ...\n")],
        get_test_report,
    );
    assert_eq!(
        r#"
# main.py
9 | def make(helper: "Helper") -> "list[Model]":
                                        ^
Rename locations:
7 | class Model: ...
          ^^^^^
9 | def make(helper: "Helper") -> "list[Model]":
                                        ^^^^^
11 |     return [Model()]
                 ^^^^^

12 | x: "Helper | None" = None
         ^
Rename locations:
5 |     from lib import Helper
                        ^^^^^^
9 | def make(helper: "Helper") -> "list[Model]":
                      ^^^^^^
12 | x: "Helper | None" = None
         ^^^^^^


# lib.py
"#
        .trim(),
        report.trim(),
    );
}

#[test]
fn test_rename_method_in_compound_statement_of_class_body() {
    let lib = r#"flag = bool()
class C:
    if flag:
        def meth(self): pass
class D:
    try:
        int()
    except ImportError:
        def meth(self): pass
class E:
    if flag:
        try:
            def meth(self): pass
        finally:
            pass
C().meth()
D().meth()
E().meth()
"#;
    let main = "from lib import C, D, E\nC().meth()\nD().meth()\nE().meth()\n";
    assert_eq!(
        rename_from_each_occurrence(&[("lib.py", lib), ("main.py", main)], "meth"),
        r#"From lib.py:4:13, lib.py:16:5, main.py:2:5:
lib.py:4:         def renamed(self): pass
lib.py:16: C().renamed()
main.py:2: C().renamed()

From lib.py:9:13, lib.py:17:5, main.py:3:5:
lib.py:9:         def renamed(self): pass
lib.py:17: D().renamed()
main.py:3: D().renamed()

From lib.py:13:17, lib.py:18:5, main.py:4:5:
lib.py:13:             def renamed(self): pass
lib.py:18: E().renamed()
main.py:4: E().renamed()
"#,
    );
}

#[test]
fn test_rename_method_in_else_of_class_body() {
    let lib = r#"flag = bool()
class C:
    if flag:
        pass
    else:
        def meth(self): pass
C().meth()
"#;
    let main = "from lib import C\nC().meth()\n";
    assert_eq!(
        rename_from_each_occurrence(&[("lib.py", lib), ("main.py", main)], "meth"),
        r#"From lib.py:6:13, lib.py:7:5, main.py:2:5:
lib.py:6:         def renamed(self): pass
lib.py:7: C().renamed()
main.py:2: C().renamed()
"#,
    );
}

// A function in a compound statement of a function body is local to that function, even when the
// function is a method.
#[test]
fn test_rename_function_in_compound_statement_outside_class_body() {
    let lib = r#"flag = bool()
if flag:
    def meth(): pass
class C:
    def outer(self):
        if flag:
            def meth(): pass
            meth()
    def meth(self): pass
meth()
C().meth()
"#;
    let main = "from lib import C\nC().meth()\n";
    assert_eq!(
        rename_from_each_occurrence(&[("lib.py", lib), ("main.py", main)], "meth"),
        r#"From lib.py:3:9, lib.py:10:1:
lib.py:3:     def renamed(): pass
lib.py:10: renamed()

From lib.py:7:17, lib.py:8:13:
lib.py:7:             def renamed(): pass
lib.py:8:             renamed()

From lib.py:9:9, lib.py:11:5, main.py:2:5:
lib.py:9:     def renamed(self): pass
lib.py:11: C().renamed()
main.py:2: C().renamed()
"#,
    );
}

/// The original name in `from lib import f as g` refers to `lib.f`, as `f` in `from lib import f`
/// does. The alias `g` is a separate name.
#[test]
fn test_rename_original_name_of_import_alias() {
    let files = [
        ("lib.py", "def f(): pass\n"),
        ("main.py", "from lib import f as g\ng()\n"),
    ];
    assert_eq!(
        rename_from_each_occurrence(&files, "f"),
        r#"From lib.py:1:5, main.py:1:17:
lib.py:1: def renamed(): pass
main.py:1: from lib import renamed as g
"#,
    );
    assert_eq!(
        rename_from_each_occurrence(&files, "g"),
        r#"From main.py:1:22, main.py:2:1:
main.py:1: from lib import f as renamed
main.py:2: renamed()
"#,
    );
}

/// `from lib import f as g` in `mid` defines a new name `g`, so `from mid import g` refers to
/// `mid.g`, not to `lib.f`.
#[test]
fn test_rename_through_import_alias_reexport() {
    let files = [
        ("lib.py", "def f(): pass\n"),
        ("mid.py", "from lib import f as g\n"),
        ("main.py", "from mid import g\ng()\n"),
    ];
    assert_eq!(
        rename_from_each_occurrence(&files, "f"),
        r#"From lib.py:1:5, mid.py:1:17:
lib.py:1: def renamed(): pass
mid.py:1: from lib import renamed as g
"#,
    );
    assert_eq!(
        rename_from_each_occurrence(&files, "g"),
        r#"From mid.py:1:22, main.py:1:17, main.py:2:1:
main.py:1: from mid import renamed
main.py:2: renamed()
mid.py:1: from lib import f as renamed
"#,
    );
}

/// A same-name alias, as in the stub re-export idiom `from .impl import f as f`, does not rename
/// anything, so it is the same symbol as `impl.f`.
#[test]
fn test_rename_same_name_import_alias() {
    assert_eq!(
        rename_from_each_occurrence(
            &[
                ("pkg/__init__.pyi", "from .impl import f as f\n"),
                ("pkg/impl.py", "def f(): pass\n"),
                ("main.py", "from pkg import f\nf()\n"),
            ],
            "f"
        ),
        r#"From pkg/__init__.pyi:1:19, pkg/__init__.pyi:1:24, pkg/impl.py:1:5, main.py:1:17, main.py:2:1:
main.py:1: from pkg import renamed
main.py:2: renamed()
pkg/__init__.pyi:1: from .impl import renamed as renamed
pkg/impl.py:1: def renamed(): pass
"#,
    );
    assert_eq!(
        rename_from_each_occurrence(
            &[
                ("lib.py", "def f(): pass\n"),
                ("main.py", "from lib import f as f\nf()\n"),
            ],
            "f"
        ),
        r#"From lib.py:1:5, main.py:1:17, main.py:1:22, main.py:2:1:
lib.py:1: def renamed(): pass
main.py:1: from lib import renamed as renamed
main.py:2: renamed()
"#,
    );
}

/// Each alias in a chain of renamed re-exports is its own name.
#[test]
fn test_rename_chained_import_aliases() {
    let files = [
        ("lib.py", "def f(): pass\n"),
        ("mid.py", "from lib import f as g\n"),
        ("mid2.py", "from mid import g as h\n"),
        ("main.py", "from mid2 import h\nh()\n"),
    ];
    assert_eq!(
        rename_from_each_occurrence(&files, "f"),
        r#"From lib.py:1:5, mid.py:1:17:
lib.py:1: def renamed(): pass
mid.py:1: from lib import renamed as g
"#,
    );
    assert_eq!(
        rename_from_each_occurrence(&files, "g"),
        r#"From mid.py:1:22, mid2.py:1:17:
mid.py:1: from lib import f as renamed
mid2.py:1: from mid import renamed as h
"#,
    );
    assert_eq!(
        rename_from_each_occurrence(&files, "h"),
        r#"From mid2.py:1:22, main.py:1:18, main.py:2:1:
main.py:1: from mid2 import renamed
main.py:2: renamed()
mid2.py:1: from mid import g as renamed
"#,
    );
}

/// A same-name alias is the imported symbol, so `__all__` names it with the symbol.
#[test]
fn test_rename_same_name_import_alias_in_dunder_all() {
    let files = [
        (
            "pkg/__init__.py",
            "from .impl import f as f\n__all__ = [\"f\"]\n",
        ),
        ("pkg/impl.py", "def f(): pass\n"),
        ("main.py", "from pkg import f\nf()\n"),
    ];
    assert_eq!(
        rename_from_each_occurrence(&files, "f"),
        r#"From pkg/__init__.py:1:19, pkg/__init__.py:1:24, pkg/__init__.py:2:13, pkg/impl.py:1:5, main.py:1:17, main.py:2:1:
main.py:1: from pkg import renamed
main.py:2: renamed()
pkg/__init__.py:1: from .impl import renamed as renamed
pkg/__init__.py:2: __all__ = ["renamed"]
pkg/impl.py:1: def renamed(): pass
"#,
    );
}

/// A star import and a module attribute reach the alias in `mid`, not `lib.f`.
#[test]
fn test_rename_import_alias_reexport_through_star_import_and_module_attribute() {
    let files = [
        ("lib.py", "def f(): pass\n"),
        ("mid.py", "from lib import f as g\n"),
        ("star.py", "from mid import *\ng()\n"),
        ("attr.py", "import mid\nmid.g()\n"),
    ];
    assert_eq!(
        rename_from_each_occurrence(&files, "f"),
        r#"From lib.py:1:5, mid.py:1:17:
lib.py:1: def renamed(): pass
mid.py:1: from lib import renamed as g
"#,
    );
    assert_eq!(
        rename_from_each_occurrence(&files, "g"),
        r#"From mid.py:1:22, star.py:2:1, attr.py:2:5:
attr.py:2: mid.renamed()
mid.py:1: from lib import f as renamed
star.py:2: renamed()
"#,
    );
}

/// `import lib as alias` in `mid` defines a new name `alias`, which `main` imports.
#[test]
fn test_rename_module_alias_reexport() {
    let files = [
        ("lib.py", "def f(): pass\n"),
        ("mid.py", "import lib as alias\n"),
        ("main.py", "from mid import alias\nalias.f()\n"),
    ];
    assert_eq!(
        rename_from_each_occurrence(&files, "alias"),
        r#"From mid.py:1:15, main.py:1:17, main.py:2:1:
main.py:1: from mid import renamed
main.py:2: renamed.f()
mid.py:1: import lib as renamed
"#,
    );
}

/// In `from pkg import sub as s`, `sub` is the submodule, which rename refuses, and `s` is a new
/// name.
#[test]
fn test_rename_renamed_submodule_import() {
    let files = [
        ("pkg/__init__.py", ""),
        ("pkg/sub.py", "def f(): pass\n"),
        ("main.py", "from pkg import sub as s\ns.f()\n"),
    ];
    assert_eq!(
        rename_from_each_occurrence(&files, "sub"),
        r#"From main.py:1:17 (prepare rename refused):
Cannot rename `pkg.sub`: it is a module, so rename its file or directory instead
"#,
    );
    assert_eq!(
        rename_from_each_occurrence(&files, "s"),
        r#"From main.py:1:24, main.py:2:1:
main.py:1: from pkg import sub as renamed
main.py:2: renamed.f()
"#,
    );
}

/// The name `foo` in `import foo` is the module's, so rename refuses there. Every other occurrence of
/// the variable renames all of it, and the import gets an alias.
#[test]
fn test_rename_imported_module_adds_alias() {
    assert_eq!(
        rename_from_each_occurrence(
            &[
                ("foo.py", "x = 1\nclass C: ...\n"),
                (
                    "main.py",
                    "try:\n    import foo\nexcept ImportError:\n    foo = None\n__all__ = [\"foo\"]\ny: \"foo.C\" = foo.C()\ndef f():\n    global foo\n    foo = None\ndef g(foo):\n    return foo\ndel foo\n"
                ),
            ],
            "foo"
        ),
        r#"From main.py:2:12 (prepare rename refused):
Cannot rename `foo`: the import would no longer find it, so rename a use of `foo` to give it an alias in this file

From main.py:4:5, main.py:5:13, main.py:6:5, main.py:6:14, main.py:8:12, main.py:9:5, main.py:12:5:
main.py:2:     import foo as renamed
main.py:4:     renamed = None
main.py:5: __all__ = ["renamed"]
main.py:6: y: "renamed.C" = renamed.C()
main.py:8:     global renamed
main.py:9:     renamed = None
main.py:12: del renamed

From main.py:10:7, main.py:11:12:
main.py:10: def g(renamed):
main.py:11:     return renamed
"#,
    );
}

/// The same for an import that binds a `global` name, and for a `nonlocal` name that an import binds.
#[test]
fn test_rename_module_imported_in_function() {
    assert_eq!(
        rename_from_each_occurrence(
            &[
                ("foo.py", "x = 1\nclass C: ...\n"),
                (
                    "main.py",
                    "foo = None\ndef load():\n    global foo\n    import foo\ndef f():\n    import foo\n    def g():\n        nonlocal foo\n        foo = None\n    return foo\nfoo.x\n"
                ),
            ],
            "foo"
        ),
        r#"From main.py:1:1, main.py:3:12, main.py:11:1:
main.py:1: renamed = None
main.py:3:     global renamed
main.py:4:     import foo as renamed
main.py:11: renamed.x

From main.py:4:12 (prepare rename refused), main.py:6:12 (prepare rename refused):
Cannot rename `foo`: the import would no longer find it, so rename a use of `foo` to give it an alias in this file

From main.py:8:18, main.py:9:9, main.py:10:12:
main.py:6:     import foo as renamed
main.py:8:         nonlocal renamed
main.py:9:         renamed = None
main.py:10:     return renamed
"#,
    );
}

/// The same for a submodule that `from pkg import sub` imports.
#[test]
fn test_rename_imported_submodule_adds_alias() {
    assert_eq!(
        rename_from_each_occurrence(
            &[
                ("pkg/__init__.py", ""),
                ("pkg/sub.py", "x = 1\n"),
                ("pkg/other.py", "from . import sub\nsub.x\n"),
                ("main.py", "from pkg import sub\nsub.x\n"),
            ],
            "sub"
        ),
        r#"From pkg/other.py:1:15 (prepare rename refused), main.py:1:17 (prepare rename refused):
Cannot rename `sub`: the import would no longer find it, so rename a use of `sub` to give it an alias in this file

From pkg/other.py:2:1:
pkg/other.py:1: from . import sub as renamed
pkg/other.py:2: renamed.x

From main.py:2:1:
main.py:1: from pkg import sub as renamed
main.py:2: renamed.x
"#,
    );
}

/// The module itself does not change, so it can be outside the project, or missing.
#[test]
fn test_rename_module_outside_project_adds_alias() {
    assert_eq!(
        rename_from_each_occurrence(&[("main.py", "import os, sys\nos.getcwd()\n"),], "os"),
        r#"From main.py:1:8 (prepare rename refused):
Cannot rename `os`: the import would no longer find it, so rename a use of `os` to give it an alias in this file

From main.py:2:1:
main.py:1: import os as renamed, sys
main.py:2: renamed.getcwd()
"#,
    );
    assert_eq!(
        rename_from_each_occurrence(&[("main.py", "import missing\nmissing.x\n"),], "missing"),
        r#"From main.py:1:8 (prepare rename refused):
Cannot rename `missing`: the import would no longer find it, so rename a use of `missing` to give it an alias in this file

From main.py:2:1:
main.py:1: import missing as renamed
main.py:2: renamed.x
"#,
    );
}

/// Each import that binds the variable gets an alias, or a new one, whatever it imports.
#[test]
fn test_rename_variable_with_several_imports() {
    assert_eq!(
        rename_from_each_occurrence(
            &[
                ("foo.py", "x = 1\nclass C: ...\n"),
                ("fast_foo.py", "x = 1\n"),
                ("site-packages/lib.py", "foo = 1\n"),
                (
                    "main.py",
                    "try:\n    import fast_foo as foo\nexcept ImportError:\n    import foo\nif not foo.x:\n    from lib import foo\nfoo\n"
                ),
            ],
            "foo"
        ),
        r#"From site-packages/lib.py:1:1 (prepare rename refused):
Third-party symbols cannot be renamed

From main.py:2:24, main.py:5:8, main.py:7:1:
main.py:2:     import fast_foo as renamed
main.py:4:     import foo as renamed
main.py:5: if not renamed.x:
main.py:6:     from lib import foo as renamed
main.py:7: renamed

From main.py:4:12 (prepare rename refused), main.py:6:21 (prepare rename refused):
Cannot rename `foo`: the import would no longer find it, so rename a use of `foo` to give it an alias in this file
"#,
    );
}

/// The name after `as` is the variable's, which rename replaces, except where it re-exports the module
/// from a stub.
#[test]
fn test_rename_module_with_the_same_alias() {
    assert_eq!(
        rename_from_each_occurrence(
            &[
                ("foo.py", "x = 1\nclass C: ...\n"),
                ("main.py", "import foo as foo\nfoo.x\n"),
                ("stub.pyi", "import foo as foo\ny: foo.C\n"),
            ],
            "foo"
        ),
        r#"From main.py:1:8 (prepare rename refused), stub.pyi:1:8 (prepare rename refused):
Cannot rename `foo`: it is a module, so rename its file or directory instead

From main.py:1:15, main.py:2:1:
main.py:1: import foo as renamed
main.py:2: renamed.x

From stub.pyi:1:15 (prepare rename refused), stub.pyi:2:4 (prepare rename refused):
Cannot rename `foo`: other files find that name in a stub
"#,
    );
    assert_eq!(
        rename_from_each_occurrence(
            &[
                ("pkg/__init__.py", ""),
                ("pkg/sub.py", "class C: ...\n"),
                ("main.py", "from pkg import sub as sub\nsub.C\n"),
                ("stub.pyi", "from pkg import sub as sub\ny: sub.C\n"),
            ],
            "sub"
        ),
        r#"From main.py:1:17 (prepare rename refused), stub.pyi:1:17 (prepare rename refused):
Cannot rename `pkg.sub`: it is a module, so rename its file or directory instead

From main.py:1:24, main.py:2:1:
main.py:1: from pkg import sub as renamed
main.py:2: renamed.C

From stub.pyi:1:24 (prepare rename refused), stub.pyi:2:4 (prepare rename refused):
Cannot rename `sub`: other files find that name in a stub
"#,
    );
}

/// `import a.b` binds `a`, and `import a.b as c` would bind `c` to `a.b`, so rename refuses a variable
/// that such an import binds. The function in `scopes.py` has a variable `a` of its own.
#[test]
fn test_rename_refuses_dotted_import() {
    assert_eq!(
        rename_from_each_occurrence(
            &[
                ("a/__init__.py", ""),
                ("a/b.py", "x = 1\n"),
                ("main.py", "import a\nimport a.b\na.b.x\n"),
                (
                    "load.py",
                    "a = None\ndef load():\n    global a\n    import a.b\n"
                ),
                (
                    "scopes.py",
                    "import a\ndef f():\n    import a.b\n    a.b.x\na\n"
                ),
            ],
            "a"
        ),
        r#"From main.py:1:8 (prepare rename refused), main.py:3:1 (prepare rename refused), load.py:1:1 (prepare rename refused), load.py:3:12 (prepare rename refused), scopes.py:4:5 (prepare rename refused):
Cannot rename `a`: `import a.b` binds it, and an alias there would refer to `a.b` instead

From main.py:2:8 (prepare rename refused), load.py:4:12 (prepare rename refused), scopes.py:3:12 (prepare rename refused):
Cannot rename `a`: it is a module, so rename its file or directory instead

From scopes.py:1:8 (prepare rename refused):
Cannot rename `a`: the import would no longer find it, so rename a use of `a` to give it an alias in this file

From scopes.py:5:1:
scopes.py:1: import a as renamed
scopes.py:5: renamed
"#,
    );
    assert_eq!(
        rename_from_each_occurrence(
            &[
                ("a/__init__.py", ""),
                ("a/b.py", "x = 1\n"),
                ("main.py", "import a.b\na.b.x\n"),
                ("lib.py", "from a.b import x\n"),
            ],
            "b"
        ),
        r#"From main.py:1:10 (prepare rename refused), main.py:2:3 (prepare rename refused), lib.py:1:8 (prepare rename refused):
Cannot rename `a.b`: it is a module, so rename its file or directory instead
"#,
    );
}

/// A star import has no place for an alias, so rename refuses a name that it binds to a module, also
/// one in `__all__` that its module does not define, as `sub` in `pkg`.
#[test]
fn test_rename_refuses_star_import_of_module() {
    assert_eq!(
        rename_from_each_occurrence(
            &[
                ("foo.py", "x = 1\nclass C: ...\n"),
                ("lib.py", "import foo\n"),
                ("main.py", "from lib import *\nfoo.x\n"),
                ("both.py", "import foo\nfrom lib import *\nfoo.x\n"),
            ],
            "foo"
        ),
        r#"From lib.py:1:8 (prepare rename refused), both.py:1:8 (prepare rename refused):
Cannot rename `foo`: the import would no longer find it, so rename a use of `foo` to give it an alias in this file

From main.py:2:1 (prepare rename refused), both.py:3:1 (prepare rename refused):
Cannot rename `foo`: a star import binds it, which cannot give it an alias
"#,
    );
    assert_eq!(
        rename_from_each_occurrence(
            &[
                ("pkg/__init__.py", "__all__ = [\"sub\"]\n"),
                ("pkg/sub.py", "x = 1\n"),
                ("main.py", "from pkg import *\nsub.x\n"),
            ],
            "sub"
        ),
        r#"From pkg/__init__.py:1:13 (prepare rename refused):
Third-party symbols cannot be renamed

From main.py:2:1 (prepare rename refused):
Cannot rename `sub`: a star import binds it, which cannot give it an alias
"#,
    );
}

/// An import in a class body also binds an attribute of the class. One in a method does not.
#[test]
fn test_rename_refuses_import_in_class_body() {
    assert_eq!(
        rename_from_each_occurrence(
            &[
                ("foo.py", "x = 1\nclass C: ...\n"),
                (
                    "main.py",
                    "class A:\n    import foo\n    y = foo.x\n    def f(self):\n        import foo\n        return foo.x\nA.foo.x\n"
                ),
            ],
            "foo"
        ),
        r#"From main.py:2:12 (prepare rename refused), main.py:3:9 (prepare rename refused), main.py:7:3 (prepare rename refused):
Cannot rename `foo`: a class body imports it, so it is an attribute of the class

From main.py:5:16 (prepare rename refused):
Cannot rename `foo`: the import would no longer find it, so rename a use of `foo` to give it an alias in this file

From main.py:6:16:
main.py:5:         import foo as renamed
main.py:6:         return renamed.x
"#,
    );
}

/// Other files find the name in the stub, if there is one, so rename refuses it in the source file.
/// In the stub itself, a plain `import foo` does not export the name.
// Bug: from `main.pyi`, rename changes `other.py` too, which still finds `foo` in `main.py` at run
// time.
#[test]
fn test_rename_refuses_module_that_stub_exports() {
    assert_eq!(
        rename_from_each_occurrence(
            &[
                ("foo.py", "x = 1\nclass C: ...\n"),
                ("lib.py", "import foo\nfoo.x\n"),
                ("lib.pyi", "foo: object\n"),
                ("main.py", "import foo\nfoo.x\n"),
                ("main.pyi", "import foo\ny: foo.C\n"),
                ("other.py", "from main import foo\nfoo\n"),
            ],
            "foo"
        ),
        r#"From lib.py:1:8 (prepare rename refused), lib.py:2:1 (prepare rename refused), main.py:1:8 (prepare rename refused), main.py:2:1 (prepare rename refused):
Cannot rename `foo`: other files find that name in a stub

From lib.pyi:1:1:
lib.pyi:1: renamed: object

From main.pyi:1:8 (prepare rename refused), other.py:1:18 (prepare rename refused):
Cannot rename `foo`: the import would no longer find it, so rename a use of `foo` to give it an alias in this file

From main.pyi:2:4:
main.pyi:1: import foo as renamed
main.pyi:2: y: renamed.C
other.py:1: from main import renamed
other.py:2: renamed

From other.py:2:1:
other.py:1: from main import foo as renamed
other.py:2: renamed
"#,
    );
}

/// `foo` in `main` has two definitions, so other files import the variable and not the module. Rename
/// makes the same edits from each of them, and gives the import in `main` an alias. Only the file of
/// the occurrence is open.
#[test]
fn test_rename_imported_module_in_other_files() {
    assert_eq!(
        rename_from_each_occurrence(
            &[
                ("foo.py", "x = 1\nclass C: ...\n"),
                (
                    "main.py",
                    "try:\n    import foo\nexcept ImportError:\n    foo = None\nfoo.x\n"
                ),
                ("other.py", "from main import foo\nfoo.x\n"),
                ("third.py", "from other import foo\nfoo.x\n"),
                ("attribute.py", "import main\nmain.foo.x\n"),
                ("renamed.py", "from main import foo as f\nf.x\n"),
                ("star.py", "from main import *\nfoo.x\n"),
            ],
            "foo"
        ),
        r#"From main.py:2:12 (prepare rename refused):
Cannot rename `foo`: the import would no longer find it, so rename a use of `foo` to give it an alias in this file

From main.py:4:5, main.py:5:1, other.py:1:18, other.py:2:1, third.py:1:19, third.py:2:1, attribute.py:2:6, renamed.py:1:18, star.py:2:1:
attribute.py:2: main.renamed.x
main.py:2:     import foo as renamed
main.py:4:     renamed = None
main.py:5: renamed.x
other.py:1: from main import renamed
other.py:2: renamed.x
renamed.py:1: from main import renamed as f
star.py:2: renamed.x
third.py:1: from other import renamed
third.py:2: renamed.x
"#,
    );
}

/// The import that binds `foo` in `main` can be in a function that declares it `global`. A method that
/// has the name of a module that its file imports is not a variable of that file.
#[test]
fn test_rename_name_of_module_that_other_file_imports() {
    assert_eq!(
        rename_from_each_occurrence(
            &[
                ("foo.py", "x = 1\nclass C: ...\n"),
                (
                    "main.py",
                    "foo = None\ndef load():\n    global foo\n    import foo\n"
                ),
                ("other.py", "import main\nmain.foo\n"),
            ],
            "foo"
        ),
        r#"From main.py:1:1, main.py:3:12, other.py:2:6:
main.py:1: renamed = None
main.py:3:     global renamed
main.py:4:     import foo as renamed
other.py:2: main.renamed

From main.py:4:12 (prepare rename refused):
Cannot rename `foo`: the import would no longer find it, so rename a use of `foo` to give it an alias in this file
"#,
    );
    assert_eq!(
        rename_from_each_occurrence(
            &[
                ("foo.py", "x = 1\nclass C: ...\n"),
                (
                    "main.py",
                    "import foo\nclass A:\n    def foo(self): ...\ndef f():\n    import foo\n"
                ),
                ("other.py", "from main import A\nA().foo()\n"),
            ],
            "foo"
        ),
        r#"From main.py:1:8 (prepare rename refused), main.py:5:12 (prepare rename refused):
Cannot rename `foo`: the import would no longer find it, so rename a use of `foo` to give it an alias in this file

From main.py:3:9, other.py:2:5:
main.py:3:     def renamed(self): ...
other.py:2: A().renamed()
"#,
    );
}

/// A name that holds a module is an ordinary variable if an import gives it an alias, also the
/// module's own name, or if an assignment binds it.
#[test]
fn test_rename_ordinary_variable_that_holds_module() {
    assert_eq!(
        rename_from_each_occurrence(
            &[
                ("pkg/__init__.py", ""),
                ("pkg/foo.py", "x = 1\n"),
                ("alias.py", "import pkg.foo as foo\n"),
                (
                    "main.py",
                    "import alias\nfrom alias import foo\nfoo.x\nalias.foo.x\n"
                ),
            ],
            "foo"
        ),
        r#"From alias.py:1:12 (prepare rename refused):
Cannot rename `pkg.foo`: it is a module, so rename its file or directory instead

From alias.py:1:19, main.py:2:19, main.py:3:1, main.py:4:7:
alias.py:1: import pkg.foo as renamed
main.py:2: from alias import renamed
main.py:3: renamed.x
main.py:4: alias.renamed.x
"#,
    );
    assert_eq!(
        rename_from_each_occurrence(
            &[
                ("pkg/__init__.py", ""),
                ("pkg/foo.py", "x = 1\n"),
                ("assigned.py", "import pkg.foo\nfoo = pkg.foo\n"),
                (
                    "main.py",
                    "import assigned\nfrom assigned import foo\nfoo.x\nassigned.foo.x\n"
                ),
            ],
            "foo"
        ),
        r#"From assigned.py:1:12 (prepare rename refused), assigned.py:2:11 (prepare rename refused):
Cannot rename `pkg.foo`: it is a module, so rename its file or directory instead

From assigned.py:2:1, main.py:2:22, main.py:3:1, main.py:4:10:
assigned.py:2: renamed = pkg.foo
main.py:2: from assigned import renamed
main.py:3: renamed.x
main.py:4: assigned.renamed.x
"#,
    );
}

/// An assignment in a function to a `global` name that an import binds is part of the variable that
/// other files import.
#[test]
fn test_rename_from_global_assignment_changes_other_files() {
    assert_eq!(
        rename_from_each_occurrence(
            &[
                ("foo.py", "x = 1\n"),
                (
                    "main.py",
                    "import foo\ndef reset():\n    global foo\n    foo = None\n"
                ),
                ("other.py", "from main import foo\nfoo\n"),
            ],
            "foo"
        ),
        r#"From main.py:1:8 (prepare rename refused), other.py:1:18 (prepare rename refused):
Cannot rename `foo`: the import would no longer find it, so rename a use of `foo` to give it an alias in this file

From main.py:3:12, main.py:4:5:
main.py:1: import foo as renamed
main.py:3:     global renamed
main.py:4:     renamed = None
other.py:1: from main import renamed
other.py:2: renamed

From other.py:2:1:
other.py:1: from main import foo as renamed
other.py:2: renamed
"#,
    );
}

/// `from pkg import foo` finds the module at the start of its file, where the first line can define
/// a name `foo` too, as a function or by another import.
#[test]
fn test_rename_name_of_own_module_on_first_line() {
    assert_eq!(
        rename_from_each_occurrence(
            &[
                ("pkg/__init__.py", ""),
                ("pkg/foo.py", "def foo(): ...\n"),
                ("main.py", "from pkg import foo\nfoo.foo()\n"),
            ],
            "foo"
        ),
        r#"From pkg/foo.py:1:5, main.py:2:5:
main.py:2: foo.renamed()
pkg/foo.py:1: def renamed(): ...

From main.py:1:17 (prepare rename refused):
Cannot rename `foo`: the import would no longer find it, so rename a use of `foo` to give it an alias in this file

From main.py:2:1:
main.py:1: from pkg import foo as renamed
main.py:2: renamed.foo()
"#,
    );
    assert_eq!(
        rename_from_each_occurrence(
            &[
                ("lib/__init__.py", ""),
                ("lib/foo.py", "x = 1\n"),
                ("pkg/__init__.py", ""),
                ("pkg/foo.py", "from lib import foo\nfoo.x\n"),
                ("main.py", "from pkg import foo\nfoo.foo\n"),
            ],
            "foo"
        ),
        r#"From pkg/foo.py:1:17 (prepare rename refused), main.py:1:17 (prepare rename refused):
Cannot rename `foo`: the import would no longer find it, so rename a use of `foo` to give it an alias in this file

From pkg/foo.py:2:1:
main.py:2: foo.renamed
pkg/foo.py:1: from lib import foo as renamed
pkg/foo.py:2: renamed.x

From main.py:2:1:
main.py:1: from pkg import foo as renamed
main.py:2: renamed.foo

From main.py:2:5 (prepare rename refused):
Cannot rename `lib.foo`: it is a module, so rename its file or directory instead
"#,
    );
}

/// An import in a function binds a local variable, so a global variable with the same name is not a
/// module.
#[test]
fn test_rename_variable_that_a_function_imports_locally() {
    assert_eq!(
        rename_from_each_occurrence(
            &[
                ("foo.py", "x = 1\n"),
                (
                    "main.py",
                    r#"foo = None
def f():
    import foo
    foo.x
def g():
    return foo
"#
                ),
                (
                    "other.py",
                    "from main import foo\nimport main\nfoo\nmain.foo\n"
                ),
            ],
            "foo"
        ),
        r#"From main.py:1:1, main.py:6:12, other.py:1:18, other.py:3:1, other.py:4:6:
main.py:1: renamed = None
main.py:6:     return renamed
other.py:1: from main import renamed
other.py:3: renamed
other.py:4: main.renamed

From main.py:3:12 (prepare rename refused):
Cannot rename `foo`: the import would no longer find it, so rename a use of `foo` to give it an alias in this file

From main.py:4:5:
main.py:3:     import foo as renamed
main.py:4:     renamed.x
"#,
    );
}

/// An import after a `return` or a `raise`, or in a function that is not checked, binds its name. One
/// in code that is ruled out does not, so rename leaves it alone, but can start at the name that it
/// imports under an alias.
#[test]
fn test_rename_import_in_code_that_does_not_run_or_is_not_checked() {
    let env = TestEnv::new_with_untyped_def_behavior(UntypedDefBehavior::SkipAndInferReturnAny);
    assert_eq!(
        rename_from_each_occurrence_in(
            env,
            &[
                ("lib.py", "def foo() -> None: ...\n"),
                (
                    "main.py",
                    r#"def f() -> None:
    return
    from lib import foo
def g() -> None:
    raise ValueError
    from lib import foo
def h():
    from lib import foo
    foo()
if False:
    from lib import foo as bar
"#
                ),
            ],
            "foo"
        ),
        r#"From lib.py:1:5, main.py:3:21, main.py:6:21, main.py:8:21, main.py:9:5, main.py:11:21:
lib.py:1: def renamed() -> None: ...
main.py:3:     from lib import renamed
main.py:6:     from lib import renamed
main.py:8:     from lib import renamed
main.py:9:     renamed()
"#,
    );
}

/// An alias of a name from a missing module is a variable that other files can import. From another
/// file, rename does not find the alias, so the import there gets an alias of its own.
#[test]
fn test_rename_alias_of_name_from_missing_module() {
    assert_eq!(
        rename_from_each_occurrence(
            &[
                ("main.py", "from missing import foo as bar\nbar\n"),
                ("other.py", "from main import bar\nbar\n"),
            ],
            "bar"
        ),
        r#"From main.py:1:28, main.py:2:1:
main.py:1: from missing import foo as renamed
main.py:2: renamed
other.py:1: from main import renamed
other.py:2: renamed

From other.py:1:18 (prepare rename refused):
Cannot rename `bar`: the import would no longer find it, so rename a use of `bar` to give it an alias in this file

From other.py:2:1:
other.py:1: from main import bar as renamed
other.py:2: renamed
"#,
    );
}

/// Another file imports a missing module by its name.
#[test]
fn test_rename_missing_module_from_other_file() {
    assert_eq!(
        rename_from_each_occurrence(
            &[
                ("main.py", "import foo\nfoo.x\n"),
                ("other.py", "from main import foo\nfoo.x\n"),
            ],
            "foo"
        ),
        r#"From main.py:1:8 (prepare rename refused), other.py:1:18 (prepare rename refused):
Cannot rename `foo`: the import would no longer find it, so rename a use of `foo` to give it an alias in this file

From main.py:2:1:
main.py:1: import foo as renamed
main.py:2: renamed.x
other.py:1: from main import renamed
other.py:2: renamed.x

From other.py:2:1:
other.py:1: from main import foo as renamed
other.py:2: renamed.x
"#,
    );
}

/// A function in another file imports the alias of a missing module. Rename does not find the alias
/// from there, so the import gets an alias of its own.
#[test]
fn test_rename_alias_of_missing_module_from_other_file() {
    assert_eq!(
        rename_from_each_occurrence(
            &[
                ("main.py", "import missing.sub as foo\nfoo.x\n"),
                (
                    "other.py",
                    "def f():\n    from main import foo\n    foo.x\n"
                ),
            ],
            "foo"
        ),
        r#"From main.py:1:23, main.py:2:1:
main.py:1: import missing.sub as renamed
main.py:2: renamed.x
other.py:2:     from main import renamed
other.py:3:     renamed.x

From other.py:2:22 (prepare rename refused):
Cannot rename `foo`: the import would no longer find it, so rename a use of `foo` to give it an alias in this file

From other.py:3:5:
other.py:2:     from main import foo as renamed
other.py:3:     renamed.x
"#,
    );
}

/// An annotated variable that an import binds, renamed from each file.
#[test]
fn test_rename_annotated_module_from_other_file() {
    assert_eq!(
        rename_from_each_occurrence(
            &[
                ("foo.py", "x = 1\n"),
                (
                    "main.py",
                    "from types import ModuleType\nfoo: ModuleType | None\ntry:\n    import foo\nexcept ImportError:\n    foo = None\n"
                ),
                ("other.py", "from main import foo\nfoo\n"),
            ],
            "foo"
        ),
        r#"From main.py:2:1, main.py:6:5, other.py:1:18, other.py:2:1:
main.py:2: renamed: ModuleType | None
main.py:4:     import foo as renamed
main.py:6:     renamed = None
other.py:1: from main import renamed
other.py:2: renamed

From main.py:4:12 (prepare rename refused):
Cannot rename `foo`: the import would no longer find it, so rename a use of `foo` to give it an alias in this file
"#,
    );
}

/// The definition of a name from a library is in a file that rename cannot change, so the import gets
/// an alias. The same holds for a submodule of a library, and if the configuration replaces the
/// library with `Any`, as the legacy preset does for one without types.
#[test]
fn test_rename_name_from_library_adds_alias() {
    let files = [
        ("site-packages/lib/__init__.py", "def foo(): ...\n"),
        (
            "main.py",
            r#"from lib import foo
from lib import foo as foo
from lib import foo as bar
foo()
bar()
def f():
    global foo
    foo()
__all__ = ["foo"]
"#,
        ),
        ("other.py", "from main import foo\nfoo()\n"),
    ];
    let submodule = [
        ("site-packages/lib/__init__.py", ""),
        ("site-packages/lib/sub.py", "x = 1\n"),
        ("main.py", "from lib import sub\nsub.x\n"),
        ("other.py", "from main import sub\nsub.x\n"),
    ];
    let environments: [fn() -> TestEnv; 3] = [
        TestEnv::new,
        || TestEnv::new().with_preset(Preset::Legacy),
        || TestEnv::new().with_replace_imports_with_any(&["lib", "lib.*"]),
    ];
    for env in environments {
        assert_eq!(
            rename_from_each_occurrence_in(env(), &files, "foo"),
            r#"From site-packages/lib/__init__.py:1:5 (prepare rename refused), main.py:2:17 (prepare rename refused), main.py:3:17 (prepare rename refused):
Third-party symbols cannot be renamed

From main.py:1:17 (prepare rename refused), other.py:1:18 (prepare rename refused):
Cannot rename `foo`: the import would no longer find it, so rename a use of `foo` to give it an alias in this file

From main.py:2:24, main.py:4:1, main.py:7:12, main.py:8:5, main.py:9:13:
main.py:1: from lib import foo as renamed
main.py:2: from lib import foo as renamed
main.py:4: renamed()
main.py:7:     global renamed
main.py:8:     renamed()
main.py:9: __all__ = ["renamed"]
other.py:1: from main import renamed
other.py:2: renamed()

From other.py:2:1:
other.py:1: from main import foo as renamed
other.py:2: renamed()
"#,
        );
        assert_eq!(
            rename_from_each_occurrence_in(env(), &files, "bar"),
            r#"From main.py:3:24, main.py:5:1:
main.py:3: from lib import foo as renamed
main.py:5: renamed()
"#,
        );
        assert_eq!(
            rename_from_each_occurrence_in(env(), &submodule, "sub"),
            r#"From main.py:1:17 (prepare rename refused), other.py:1:18 (prepare rename refused):
Cannot rename `sub`: the import would no longer find it, so rename a use of `sub` to give it an alias in this file

From main.py:2:1:
main.py:1: from lib import sub as renamed
main.py:2: renamed.x
other.py:1: from main import renamed
other.py:2: renamed.x

From other.py:2:1:
other.py:1: from main import sub as renamed
other.py:2: renamed.x
"#,
        );
    }
    assert_eq!(
        rename_from_each_occurrence(
            &[("main.py", "from __future__ import annotations\n")],
            "annotations"
        ),
        r#"From main.py:1:24 (prepare rename refused):
Cannot rename `annotations`: the import would no longer find it, so rename a use of `annotations` to give it an alias in this file
"#,
    );
}

/// An import of a name that is not found gets an alias too, next to one that has an alias already.
#[test]
fn test_rename_name_that_is_not_found_adds_alias() {
    assert_eq!(
        rename_from_each_occurrence(
            &[(
                "main.py",
                r#"try:
    from missing import foo
except ImportError:
    import missing.sub as foo
foo.x
from missing import foo as bar
"#
            )],
            "foo"
        ),
        r#"From main.py:2:25 (prepare rename refused):
Cannot rename `foo`: the import would no longer find it, so rename a use of `foo` to give it an alias in this file

From main.py:4:27, main.py:5:1:
main.py:2:     from missing import foo as renamed
main.py:4:     import missing.sub as renamed
main.py:5: renamed.x

From main.py:6:21 (prepare rename refused):
Third-party symbols cannot be renamed
"#,
    );
    assert_eq!(
        rename_from_each_occurrence(&[("main.py", "from ..missing import foo\nfoo\n")], "foo"),
        r#"From main.py:1:23 (prepare rename refused):
Cannot rename `foo`: the import would no longer find it, so rename a use of `foo` to give it an alias in this file

From main.py:2:1:
main.py:1: from ..missing import foo as renamed
main.py:2: renamed
"#,
    );
}

/// A name that an import and another definition in the file bind belongs to the file. From the name
/// in the import, rename changes the definition that the import finds, if it can.
// Bug: from `fast.py` or the name in the import, rename changes the variable of `main.py`, but not
// `other.py`, which imports it from there.
#[test]
fn test_rename_import_with_fallback() {
    let library = [
        ("site-packages/lib.py", "def foo(): ...\n"),
        (
            "main.py",
            r#"import sys
if sys.version_info >= (3, 0):
    from lib import foo
else:
    foo = None
foo
def f():
    global foo
    foo = None
"#,
        ),
        ("other.py", "from main import foo\nfoo\n"),
    ];
    assert_eq!(
        rename_from_each_occurrence(&library, "foo"),
        r#"From site-packages/lib.py:1:5 (prepare rename refused):
Third-party symbols cannot be renamed

From main.py:3:21 (prepare rename refused), other.py:1:18 (prepare rename refused):
Cannot rename `foo`: the import would no longer find it, so rename a use of `foo` to give it an alias in this file

From main.py:5:5 (prepare rename refused):
No definition

From main.py:6:1, main.py:8:12, main.py:9:5:
main.py:3:     from lib import foo as renamed
main.py:6: renamed
main.py:8:     global renamed
main.py:9:     renamed = None
other.py:1: from main import renamed
other.py:2: renamed

From other.py:2:1:
other.py:1: from main import foo as renamed
other.py:2: renamed
"#,
    );
    let project = [
        ("fast.py", "class Foo: ...\n"),
        (
            "main.py",
            r#"try:
    from fast import Foo
except ImportError:
    class Foo: ...
Foo()
"#,
        ),
        ("other.py", "from main import Foo\nFoo()\n"),
    ];
    assert_eq!(
        rename_from_each_occurrence(&project, "Foo"),
        r#"From fast.py:1:7, main.py:2:22:
fast.py:1: class renamed: ...
main.py:2:     from fast import renamed
main.py:4:     class renamed: ...
main.py:5: renamed()

From main.py:4:11, main.py:5:1, other.py:1:18, other.py:2:1:
main.py:2:     from fast import Foo as renamed
main.py:4:     class renamed: ...
main.py:5: renamed()
other.py:1: from main import renamed
other.py:2: renamed()
"#,
    );
}

/// An assignment can bind an imported name again, to a value that it makes from the import.
// Bug: from `lib.py`, or from the names that find its definition, rename changes the import and the
// assignment in `main.py`, but not the uses after them.
#[test]
fn test_rename_import_that_an_assignment_replaces() {
    assert_eq!(
        rename_from_each_occurrence(
            &[
                ("lib.py", "def foo(): ...\n"),
                (
                    "main.py",
                    "from functools import partial\nfrom lib import foo\nfoo = partial(foo)\nfoo()\n"
                ),
            ],
            "foo"
        ),
        r#"From lib.py:1:5, main.py:2:17:
lib.py:1: def renamed(): ...
main.py:2: from lib import renamed
main.py:3: renamed = partial(renamed)

From main.py:3:1, main.py:3:15, main.py:4:1:
main.py:2: from lib import foo as renamed
main.py:3: renamed = partial(renamed)
main.py:4: renamed()
"#,
    );
}

/// A name with definitions in two other files belongs to the file that imports both.
// Bug: from the name in an import, rename leaves the other import alone.
#[test]
fn test_rename_name_imported_from_two_files() {
    assert_eq!(
        rename_from_each_occurrence(
            &[
                ("a.py", "def foo(): ...\n"),
                ("b.py", "def foo(): ...\n"),
                (
                    "main.py",
                    r#"try:
    from b import foo
except ImportError:
    from a import foo
foo()
"#
                ),
            ],
            "foo"
        ),
        r#"From a.py:1:5, main.py:4:19:
a.py:1: def renamed(): ...
main.py:4:     from a import renamed

From b.py:1:5, main.py:2:19:
b.py:1: def renamed(): ...
main.py:2:     from b import renamed
main.py:5: renamed()

From main.py:5:1:
main.py:2:     from b import foo as renamed
main.py:4:     from a import foo as renamed
main.py:5: renamed()
"#,
    );
}

/// A file can import its own variable, from itself or through another module. Such an import changes
/// with the variable, also if the file has a stub. In a package, an import of a submodule finds that
/// instead.
#[test]
fn test_rename_variable_that_its_file_imports() {
    assert_eq!(
        rename_from_each_occurrence(
            &[
                ("pkg/__init__.py", "from .main import Foo\n"),
                (
                    "pkg/main.py",
                    r#"from typing import TYPE_CHECKING
if TYPE_CHECKING:
    from pkg import Foo
class Foo: ...
def f(x: Foo) -> Foo:
    from pkg.main import Foo
    return Foo()
"#
                ),
            ],
            "Foo"
        ),
        r#"From pkg/__init__.py:1:19, pkg/main.py:3:21, pkg/main.py:4:7, pkg/main.py:5:10, pkg/main.py:5:18, pkg/main.py:6:26, pkg/main.py:7:12:
pkg/__init__.py:1: from .main import renamed
pkg/main.py:3:     from pkg import renamed
pkg/main.py:4: class renamed: ...
pkg/main.py:5: def f(x: renamed) -> renamed:
pkg/main.py:6:     from pkg.main import renamed
pkg/main.py:7:     return renamed()
"#,
    );
    assert_eq!(
        rename_from_each_occurrence(
            &[
                (
                    "lib.py",
                    "class Foo: ...\ndef f():\n    from lib import Foo\n    return Foo()\n"
                ),
                ("lib.pyi", "class Foo: ...\n"),
            ],
            "Foo"
        ),
        r#"From lib.py:1:7, lib.py:3:21, lib.py:4:12, lib.pyi:1:7:
lib.py:1: class renamed: ...
lib.py:3:     from lib import renamed
lib.py:4:     return renamed()
lib.pyi:1: class renamed: ...
"#,
    );
    assert_eq!(
        rename_from_each_occurrence(
            &[
                (
                    "pkg/__init__.py",
                    "try:\n    from pkg import sub\nexcept ImportError:\n    sub = None\nsub\n"
                ),
                ("pkg/sub.py", "x = 1\n"),
            ],
            "sub"
        ),
        r#"From pkg/__init__.py:2:21 (prepare rename refused):
Cannot rename `sub`: the import would no longer find it, so rename a use of `sub` to give it an alias in this file

From pkg/__init__.py:4:5, pkg/__init__.py:5:1:
pkg/__init__.py:2:     from pkg import sub as renamed
pkg/__init__.py:4:     renamed = None
pkg/__init__.py:5: renamed
"#,
    );
}

/// `import foo.bar` after `import foo as f` binds `f` again, but does not name it.
#[test]
fn test_rename_alias_of_module_before_import_of_submodule() {
    assert_eq!(
        rename_from_each_occurrence(
            &[
                ("foo/__init__.py", ""),
                ("foo/bar.py", "x = 1\n"),
                ("main.py", "import foo as f\nimport foo.bar\nf.bar.x\n"),
            ],
            "f"
        ),
        r#"From main.py:1:15, main.py:3:1:
main.py:1: import foo as renamed
main.py:3: renamed.bar.x
"#,
    );
}

/// A star import, and the import of the builtins in every file, can bind a name that the file defines
/// too. They stay as they are.
#[test]
fn test_rename_variable_that_a_star_import_also_binds() {
    assert_eq!(
        rename_from_each_occurrence(
            &[
                ("foo.py", "x = 1\n"),
                ("lib.py", "import foo\ndef max(): ...\n"),
                (
                    "main.py",
                    "from lib import *\nimport foo\nfoo.x\ndef max(): ...\nmax()\n"
                ),
            ],
            "foo"
        ),
        r#"From lib.py:1:8 (prepare rename refused), main.py:2:8 (prepare rename refused):
Cannot rename `foo`: the import would no longer find it, so rename a use of `foo` to give it an alias in this file

From main.py:3:1:
main.py:2: import foo as renamed
main.py:3: renamed.x
"#,
    );
    assert_eq!(
        rename_from_each_occurrence(
            &[
                ("lib.py", "def max(): ...\n"),
                (
                    "main.py",
                    "from lib import *\nif input():\n    max = 1\n    max\n"
                ),
            ],
            "max"
        ),
        r#"From lib.py:1:5:
lib.py:1: def renamed(): ...

From main.py:3:5, main.py:4:5:
main.py:3:     renamed = 1
main.py:4:     renamed
"#,
    );
    assert_eq!(
        rename_from_each_occurrence(&[("main.py", "print(max)\n")], "max"),
        r#"From main.py:1:7 (prepare rename refused):
Third-party symbols cannot be renamed
"#,
    );
}

/// A star import and another import can find two definitions of a name. A use in a function can see
/// either, and the star import cannot give the name an alias.
// Bug: a use that only the other import reaches renames its definition, but not the use in the function.
#[test]
fn test_rename_name_that_a_star_import_and_another_import_bind() {
    assert_eq!(
        rename_from_each_occurrence(
            &[
                ("a.py", "class Foo: ...\n"),
                ("b.py", "class Foo: ...\n"),
                (
                    "main.py",
                    "from a import *\nfrom b import Foo\nFoo()\ndef f():\n    Foo()\n"
                ),
            ],
            "Foo"
        ),
        r#"From a.py:1:7:
a.py:1: class renamed: ...
main.py:5:     renamed()

From b.py:1:7, main.py:2:15, main.py:3:1:
b.py:1: class renamed: ...
main.py:2: from b import renamed
main.py:3: renamed()

From main.py:5:5 (prepare rename refused):
Cannot rename `Foo`: a star import binds it, which cannot give it an alias
"#,
    );
}

/// The string that names a type variable changes with it, also if a function declares it `global`.
#[test]
fn test_rename_global_type_variable() {
    assert_eq!(
        rename_from_each_occurrence(
            &[(
                "main.py",
                "from typing import TypeVar\ndef f():\n    global T\n    T = TypeVar(\"T\")\nT\n"
            )],
            "T"
        ),
        r#"From main.py:3:12, main.py:4:5, main.py:5:1:
main.py:3:     global renamed
main.py:4:     renamed = TypeVar("renamed")
main.py:5: renamed

From main.py:4:18 (prepare rename refused):
No definition
"#,
    );
}

/// An import in code that never runs binds nothing, although the code after it reads the name.
#[test]
fn test_rename_name_imported_in_code_that_never_runs() {
    assert_eq!(
        rename_from_each_occurrence(
            &[
                ("foo.py", "x = 1\n"),
                (
                    "main.py",
                    r#"import sys
def f():
    if sys.platform == "none":
        import foo
        foo.x
    if input():
        foo.x
"#
                ),
            ],
            "foo"
        ),
        r#"From main.py:4:16 (prepare rename refused):
Cannot rename `foo`: it is a module, so rename its file or directory instead

From main.py:5:9 (prepare rename refused):
No definition

From main.py:7:9 (prepare rename refused):
Third-party symbols cannot be renamed
"#,
    );
}

/// `import foo.bar` binds `foo`, and has no place for an alias.
// Bug: from `other.py`, rename changes the fallback in `main.py`, but not the import.
#[test]
fn test_rename_dotted_import_with_fallback_from_other_file() {
    assert_eq!(
        rename_from_each_occurrence(
            &[
                ("foo/__init__.py", ""),
                ("foo/bar.py", "x = 1\n"),
                (
                    "main.py",
                    "try:\n    import foo.bar\nexcept ImportError:\n    foo = None\nfoo\n"
                ),
                ("other.py", "from main import foo\nfoo\n"),
            ],
            "foo"
        ),
        r#"From main.py:2:12 (prepare rename refused):
Cannot rename `foo`: it is a module, so rename its file or directory instead

From main.py:4:5 (prepare rename refused), main.py:5:1 (prepare rename refused):
Cannot rename `foo`: `import foo.bar` binds it, and an alias there would refer to `foo.bar` instead

From other.py:1:18, other.py:2:1:
main.py:4:     renamed = None
main.py:5: renamed
other.py:1: from main import renamed
other.py:2: renamed
"#,
    );
}

/// A package that imports its own submodule has a variable for it, but other files find the submodule
/// by its own name whatever the package calls it. Only a star import depends on `__all__`.
#[test]
fn test_rename_submodule_in_its_package() {
    assert_eq!(
        rename_from_each_occurrence(
            &[
                ("pkg/__init__.py", "from . import sub\nsub.x\n"),
                ("pkg/sub.py", "x = 1\n"),
                (
                    "main.py",
                    "from pkg import sub\nimport pkg\nsub.x\npkg.sub.x\n"
                ),
            ],
            "sub"
        ),
        r#"From pkg/__init__.py:1:15 (prepare rename refused), main.py:1:17 (prepare rename refused):
Cannot rename `sub`: the import would no longer find it, so rename a use of `sub` to give it an alias in this file

From pkg/__init__.py:2:1:
pkg/__init__.py:1: from . import sub as renamed
pkg/__init__.py:2: renamed.x

From main.py:3:1:
main.py:1: from pkg import sub as renamed
main.py:3: renamed.x

From main.py:4:5 (prepare rename refused):
Cannot rename `pkg.sub`: it is a module, so rename its file or directory instead
"#,
    );
    assert_eq!(
        rename_from_each_occurrence(
            &[
                (
                    "pkg/__init__.py",
                    "from . import sub\n__all__ = [\"sub\"]\n"
                ),
                ("pkg/sub.py", "x = 1\n"),
                ("star.py", "from pkg import *\nsub.x\n"),
            ],
            "sub"
        ),
        r#"From pkg/__init__.py:1:15 (prepare rename refused):
Cannot rename `sub`: the import would no longer find it, so rename a use of `sub` to give it an alias in this file

From pkg/__init__.py:2:13:
pkg/__init__.py:1: from . import sub as renamed
pkg/__init__.py:2: __all__ = ["renamed"]
star.py:2: renamed.x

From star.py:2:1 (prepare rename refused):
Cannot rename `sub`: a star import binds it, which cannot give it an alias
"#,
    );
}

// The key of `b` is not a TypedDict key, so rename keeps it.
#[test]
fn test_rename_typed_dict_field() {
    let lib = "from typing import TypedDict\nclass A(TypedDict):\n    x: int\n";
    let main = "from lib import A\na: A = {\"x\": 1}\na[\"x\"]\na[\"x\"] = 2\nA(x=1)\n";
    assert_eq!(
        rename_from_each_occurrence(&[("lib.py", lib), ("main.py", main)], "x"),
        r#"From lib.py:3:5, main.py:2:10, main.py:3:4, main.py:4:4, main.py:5:3:
lib.py:3:     renamed: int
main.py:2: a: A = {"renamed": 1}
main.py:3: a["renamed"]
main.py:4: a["renamed"] = 2
main.py:5: A(renamed=1)
"#,
    );
    let one_file =
        format!("{lib}a: A = {{\"x\": 1}}\na[\"x\"]\na[\"x\"] = 2\nA(x=1)\nb = {{\"x\": 1}}\n");
    assert_eq!(
        rename_from_each_occurrence(&[("main.py", &one_file)], "x"),
        r#"From main.py:3:5, main.py:4:10, main.py:5:4, main.py:6:4, main.py:7:3:
main.py:3:     renamed: int
main.py:4: a: A = {"renamed": 1}
main.py:5: a["renamed"]
main.py:6: a["renamed"] = 2
main.py:7: A(renamed=1)

From main.py:8:7 (prepare rename refused):
No definition
"#,
    );
}

/// A field of a functional TypedDict is declared by a quoted string, so renaming it from a key
/// would replace the quotes in the declaration.
#[test]
fn test_prepare_rename_refuses_functional_typed_dict_key() {
    let source = "from typing import TypedDict\nA = TypedDict(\"A\", {\"x\": int})\na: A = {\"x\": 1}\na[\"x\"]\n";
    let (state, handle) = TestEnv::one("main", source).to_state();
    let handle = handle("main");
    let mut transaction = state.transaction();
    transaction.run(&[handle.dupe()], Require::Everything, None);
    for (position, _) in source.match_indices("\"x\"") {
        let position = TextSize::try_from(position + 1).unwrap();
        assert_eq!(
            transaction.prepare_rename(&handle, position),
            Err(RenameRefusal::NotRenamable)
        );
    }
}

/// The call selects the overload whose TypedDict accepts the dict display, so its key names only
/// that TypedDict's field.
#[test]
fn test_rename_typed_dict_key_in_overloaded_call() {
    let lib = r#"from typing import TypedDict, overload
class A(TypedDict):
    x: int
class B(TypedDict):
    x: str
@overload
def f(a: A) -> None: ...
@overload
def f(a: B) -> None: ...
def f(a: A | B) -> None: ...
"#;
    let main = "from lib import f\nf({\"x\": \"s\"})\n";
    assert_eq!(
        rename_from_each_occurrence(&[("lib.py", lib), ("main.py", main)], "x"),
        r#"From lib.py:3:5:
lib.py:3:     renamed: int

From lib.py:5:5, main.py:2:5:
lib.py:5:     renamed: str
main.py:2: f({"renamed": "s"})
"#,
    );
}

#[test]
fn test_rename_constructor_parameter_updates_keyword_arguments() {
    assert_eq!(
        rename_from_each_occurrence(
            &[
                (
                    "lib.py",
                    "class A:\n    def __init__(self, x: int) -> None: ...\n"
                ),
                ("main.py", "from lib import A\nA(x=1)\n")
            ],
            "x"
        ),
        r#"From lib.py:2:24, main.py:2:3:
lib.py:2:     def __init__(self, renamed: int) -> None: ...
main.py:2: A(renamed=1)
"#,
    );
    assert_eq!(
        rename_from_each_occurrence(
            &[
                (
                    "lib.py",
                    "class A:\n    def __new__(cls, x: int):\n        return super().__new__(cls)\n"
                ),
                ("main.py", "from lib import A\nA(x=1)\n")
            ],
            "x"
        ),
        r#"From lib.py:2:22, main.py:2:3:
lib.py:2:     def __new__(cls, renamed: int):
main.py:2: A(renamed=1)
"#,
    );
    assert_eq!(
        rename_from_each_occurrence(
            &[
                (
                    "lib.py",
                    "class Base:\n    def __init__(self, x: int) -> None: ...\nclass A(Base): ...\n"
                ),
                ("main.py", "from lib import A\nA(x=1)\n")
            ],
            "x"
        ),
        r#"From lib.py:2:24, main.py:2:3:
lib.py:2:     def __init__(self, renamed: int) -> None: ...
main.py:2: A(renamed=1)
"#,
    );
    assert_eq!(
        rename_from_each_occurrence(
            &[
                (
                    "lib.py",
                    "class A:\n    def __init__(self, x: int) -> None: ...\n"
                ),
                (
                    "main.py",
                    "from lib import A\nclass B(A):\n    def __init__(self) -> None:\n        super().__init__(x=1)\n"
                )
            ],
            "x"
        ),
        r#"From lib.py:2:24, main.py:4:26:
lib.py:2:     def __init__(self, renamed: int) -> None: ...
main.py:4:         super().__init__(renamed=1)
"#,
    );
    assert_eq!(
        rename_from_each_occurrence(
            &[(
                "main.py",
                "class A:\n    def __init__(self, x: int) -> None: ...\nA(x=1)\n"
            )],
            "x"
        ),
        r#"From main.py:2:24, main.py:3:3:
main.py:2:     def __init__(self, renamed: int) -> None: ...
main.py:3: A(renamed=1)
"#,
    );
}

#[test]
fn test_rename_inherited_field_updates_keyword_arguments() {
    assert_eq!(
        rename_from_each_occurrence(
            &[
                (
                    "lib.py",
                    "from dataclasses import dataclass\n@dataclass\nclass Base:\n    x: int\n@dataclass\nclass A(Base):\n    y: int = 0\n"
                ),
                ("main.py", "from lib import A\nA(x=1)\n")
            ],
            "x"
        ),
        r#"From lib.py:4:5, main.py:2:3:
lib.py:4:     renamed: int
main.py:2: A(renamed=1)
"#,
    );
    assert_eq!(
        rename_from_each_occurrence(
            &[
                (
                    "lib.py",
                    "from typing import NamedTuple\nclass Base(NamedTuple):\n    x: int\nclass A(Base): ...\n"
                ),
                ("main.py", "from lib import A\nA(x=1).x\n")
            ],
            "x"
        ),
        r#"From lib.py:3:5, main.py:2:3, main.py:2:8:
lib.py:3:     renamed: int
main.py:2: A(renamed=1).renamed
"#,
    );
    assert_eq!(
        rename_from_each_occurrence(
            &[(
                "main.py",
                "from dataclasses import dataclass\n@dataclass\nclass Base:\n    x: int\nclass A(Base): ...\nA(x=1)\n"
            )],
            "x"
        ),
        r#"From main.py:4:5, main.py:6:3:
main.py:4:     renamed: int
main.py:6: A(renamed=1)
"#,
    );
}

/// A keyword that only `**kwargs` accepts names no declaration.
#[test]
fn test_rename_keyword_without_parameter() {
    assert_eq!(
        rename_from_each_occurrence(
            &[(
                "main.py",
                "class A:\n    x: int = 0\n    def __init__(self, **kwargs: int) -> None: ...\nA(x=1)\n"
            )],
            "x"
        ),
        r#"From main.py:2:5:
main.py:2:     renamed: int = 0

From main.py:4:3 (prepare rename refused):
No definition
"#,
    );
    assert_eq!(
        rename_from_each_occurrence(
            &[("main.py", "def f(**kwargs: int) -> None: ...\nf(y=1)\n")],
            "y"
        ),
        r#"From main.py:2:3 (prepare rename refused):
No definition
"#,
    );
}

#[test]
fn test_rename_attribute_updates_class_pattern_keywords() {
    assert_eq!(
        rename_from_each_occurrence(
            &[
                (
                    "lib.py",
                    "from dataclasses import dataclass\n@dataclass\nclass A:\n    x: int\n"
                ),
                (
                    "main.py",
                    "from lib import A\ndef f(v: object) -> None:\n    match v:\n        case A(x=1):\n            pass\n"
                )
            ],
            "x"
        ),
        r#"From lib.py:4:5, main.py:4:16:
lib.py:4:     renamed: int
main.py:4:         case A(renamed=1):
"#,
    );
    assert_eq!(
        rename_from_each_occurrence(
            &[(
                "main.py",
                "class A:\n    x: int = 0\ndef f(v: object) -> None:\n    match v:\n        case A(x=1):\n            pass\n"
            )],
            "x"
        ),
        r#"From main.py:2:5, main.py:5:16:
main.py:2:     renamed: int = 0
main.py:5:         case A(renamed=1):
"#,
    );
}

#[test]
fn test_rename_decorated_function_parameter_updates_keyword_arguments() {
    assert_eq!(
        rename_from_each_occurrence(
            &[
                (
                    "lib.py",
                    "import functools\n@functools.cache\ndef f(x: int) -> int: ...\n"
                ),
                ("main.py", "from lib import f\nf(x=1)\n")
            ],
            "x"
        ),
        r#"From lib.py:3:7, main.py:2:3:
lib.py:3: def f(renamed: int) -> int: ...
main.py:2: f(renamed=1)
"#,
    );
}

/// `object.__init__` takes no keyword, so `x=` names nothing.
#[test]
fn test_rename_keyword_to_object_constructor() {
    assert_eq!(
        rename_from_each_occurrence(&[("main.py", "class A:\n    x: int = 0\nA(x=1)\n")], "x"),
        r#"From main.py:2:5:
main.py:2:     renamed: int = 0

From main.py:3:3 (prepare rename refused):
No definition
"#,
    );
}

/// The synthesized `__init__` leaves out a field with `init=False`, so `x=` names nothing.
#[test]
fn test_rename_keyword_to_dataclass_field_without_init() {
    assert_eq!(
        rename_from_each_occurrence(
            &[(
                "main.py",
                "from dataclasses import dataclass, field\n@dataclass\nclass A:\n    x: int = field(init=False)\nA(x=1)\n"
            )],
            "x"
        ),
        r#"From main.py:4:5:
main.py:4:     renamed: int = field(init=False)

From main.py:5:3 (prepare rename refused):
No definition
"#,
    );
}

#[test]
fn test_rename_call_parameter_updates_instance_keyword_arguments() {
    assert_eq!(
        rename_from_each_occurrence(
            &[(
                "main.py",
                "class C:\n    def __call__(self, x: int) -> None: ...\nc = C()\nc(x=1)\n"
            )],
            "x"
        ),
        r#"From main.py:2:24, main.py:4:3:
main.py:2:     def __call__(self, renamed: int) -> None: ...
main.py:4: c(renamed=1)
"#,
    );
}

/// The call passes `x` to both `__new__` and `__init__`, so rename renames both parameters.
#[test]
fn test_rename_keyword_to_new_and_init() {
    assert_eq!(
        rename_from_each_occurrence(
            &[(
                "main.py",
                "class A:\n    def __new__(cls, x: int):\n        return super().__new__(cls)\n    def __init__(self, x: int) -> None: ...\nA(x=1)\n"
            )],
            "x"
        ),
        r#"From main.py:2:22, main.py:4:24, main.py:5:3:
main.py:2:     def __new__(cls, renamed: int):
main.py:4:     def __init__(self, renamed: int) -> None: ...
main.py:5: A(renamed=1)
"#,
    );
}

/// The subject narrows to `A`, so `B.x` keeps its name.
#[test]
fn test_rename_attribute_updates_class_pattern_keywords_of_one_class() {
    assert_eq!(
        rename_from_each_occurrence(
            &[(
                "main.py",
                "class A:\n    x: int = 0\nclass B:\n    x: int = 0\ndef f(v: A | B) -> None:\n    match v:\n        case A(x=1):\n            pass\n"
            )],
            "x"
        ),
        r#"From main.py:2:5, main.py:7:16:
main.py:2:     renamed: int = 0
main.py:7:         case A(renamed=1):

From main.py:4:5:
main.py:4:     renamed: int = 0
"#,
    );
}

#[test]
fn test_rename_inherited_attribute_updates_class_pattern_keywords() {
    assert_eq!(
        rename_from_each_occurrence(
            &[
                (
                    "lib.py",
                    "class Base:\n    x: int = 0\nclass A(Base): ...\n"
                ),
                (
                    "main.py",
                    "from lib import A\ndef f(v: object) -> None:\n    match v:\n        case A(x=1):\n            pass\n"
                )
            ],
            "x"
        ),
        r#"From lib.py:2:5, main.py:4:16:
lib.py:2:     renamed: int = 0
main.py:4:         case A(renamed=1):
"#,
    );
}

/// A keyword names a parameter of what the call invokes, also when that is declared in another
/// module than the callee: the `__call__` of the wrapper that a decorator returns.
#[test]
fn test_rename_parameter_of_decorated_function_with_wrapper_parameter() {
    assert_eq!(
        rename_from_each_occurrence(
            &[
                (
                    "other.py",
                    "class Wrapper:\n    def __call__(self, x: int) -> None: ...\n"
                ),
                (
                    "lib.py",
                    "from typing import Callable\nfrom other import Wrapper\ndef deco(f: Callable[..., object]) -> Wrapper: ...\n@deco\ndef f(x: int) -> None: ...\n"
                ),
                ("main.py", "from lib import f\nf(x=1)\n"),
            ],
            "x"
        ),
        r#"From other.py:2:24, main.py:2:3:
main.py:2: f(renamed=1)
other.py:2:     def __call__(self, renamed: int) -> None: ...

From lib.py:5:7:
lib.py:5: def f(renamed: int) -> None: ...
"#,
    );
}

/// A keyword names a parameter of the function, also if an import gives the function another name, or
/// if the caller imports it from a file that has two definitions of it.
// Bug: in the second case, rename leaves the parameter of the other definition alone.
#[test]
fn test_rename_parameter_from_a_keyword_of_an_imported_function() {
    assert_eq!(
        rename_from_each_occurrence(
            &[
                ("lib.py", "def foo(x): ...\n"),
                ("main.py", "from lib import foo as bar\nbar(x=1)\n"),
            ],
            "x"
        ),
        r#"From lib.py:1:9, main.py:2:5:
lib.py:1: def foo(renamed): ...
main.py:2: bar(renamed=1)
"#,
    );
    assert_eq!(
        rename_from_each_occurrence(
            &[
                ("fast.py", "def foo(x): ...\n"),
                ("lib.py", "def foo(x): ...\n"),
                (
                    "main.py",
                    "try:\n    from fast import foo\nexcept ImportError:\n    from lib import foo\nfoo(x=1)\n"
                ),
                (
                    "other.py",
                    "import main\nfrom main import foo\nfoo(x=1)\nmain.foo(x=1)\n"
                ),
            ],
            "x"
        ),
        r#"From fast.py:1:9, main.py:5:5, other.py:3:5, other.py:4:10:
fast.py:1: def foo(renamed): ...
main.py:5: foo(renamed=1)
other.py:3: foo(renamed=1)
other.py:4: main.foo(renamed=1)

From lib.py:1:9:
lib.py:1: def foo(renamed): ...
"#,
    );
}

#[test]
fn test_rename_global_from_each_occurrence() {
    let lib = "counter = 0\ndef inc():\n    global counter\n    counter += 1\n    return counter\n";
    assert_eq!(
        rename_from_each_occurrence(
            &[("lib.py", lib), ("main.py", "import lib\nlib.counter\n")],
            "counter"
        ),
        r#"From lib.py:1:1, lib.py:3:12, lib.py:4:5, lib.py:5:12, main.py:2:5:
lib.py:1: renamed = 0
lib.py:3:     global renamed
lib.py:4:     renamed += 1
lib.py:5:     return renamed
main.py:2: lib.renamed
"#,
    );
}

#[test]
fn test_rename_nonlocal_from_each_occurrence() {
    let source = "def outer():\n    counter = 0\n    def inner():\n        nonlocal counter\n        counter = counter + 1\n        return counter\n    inner()\n    return counter\n";
    assert_eq!(
        rename_from_each_occurrence(&[("main.py", source)], "counter"),
        r#"From main.py:2:5, main.py:4:18, main.py:5:9, main.py:5:19, main.py:6:16, main.py:8:12:
main.py:2:     renamed = 0
main.py:4:         nonlocal renamed
main.py:5:         renamed = renamed + 1
main.py:6:         return renamed
main.py:8:     return renamed
"#,
    );
}

/// An assignment through `nonlocal` to a parameter of the enclosing function renames the keyword
/// argument of a call too.
#[test]
fn test_rename_nonlocal_parameter_from_each_occurrence() {
    let source = "def f(x):\n    def g():\n        nonlocal x\n        x = 2\n        return x\n    g()\n    return x\nf(x=1)\n";
    assert_eq!(
        rename_from_each_occurrence(&[("main.py", source)], "x"),
        r#"From main.py:1:7, main.py:3:18, main.py:4:9, main.py:5:16, main.py:7:12, main.py:8:3:
main.py:1: def f(renamed):
main.py:3:         nonlocal renamed
main.py:4:         renamed = 2
main.py:5:         return renamed
main.py:7:     return renamed
main.py:8: f(renamed=1)
"#,
    );
}

/// Each function declares `global cache`, and the module has no definition of `cache`: the
/// assignment in `init` binds it in the module, so rename from any occurrence renames all of them.
#[test]
fn test_rename_global_without_module_definition() {
    let source = "def init():\n    global cache\n    cache = {}\ndef get():\n    global cache\n    return cache\n";
    assert_eq!(
        rename_from_each_occurrence(&[("main.py", source)], "cache"),
        r#"From main.py:2:12, main.py:3:5, main.py:5:12, main.py:6:12:
main.py:2:     global renamed
main.py:3:     renamed = {}
main.py:5:     global renamed
main.py:6:     return renamed
"#,
    );
}

/// Rename from a base declaration or from any member that overrides it renames the base
/// declaration, every override, and every access, but not a member with the same name in an
/// unrelated class.
#[test]
fn test_rename_member_and_overrides() {
    let main = r#"from lib import A
class B(A):
    def method(self): pass
B().method()
class C(A):
    def method(self): pass
C().method()
class D:
    def method(self): pass
D().method()
"#;
    assert_eq!(
        rename_from_each_occurrence(
            &[
                ("lib.py", "class A:\n    def method(self): pass\n"),
                ("main.py", main)
            ],
            "method"
        ),
        r#"From lib.py:2:9, main.py:3:9, main.py:4:5, main.py:6:9, main.py:7:5:
lib.py:2:     def renamed(self): pass
main.py:3:     def renamed(self): pass
main.py:4: B().renamed()
main.py:6:     def renamed(self): pass
main.py:7: C().renamed()

From main.py:9:9, main.py:10:5:
main.py:9:     def renamed(self): pass
main.py:10: D().renamed()
"#,
    );
    assert_eq!(
        rename_from_each_occurrence(
            &[
                ("lib.py", "class A:\n    field: int = 1\n"),
                (
                    "main.py",
                    "from lib import A\nclass B(A):\n    field = 2\nB.field\nclass D:\n    field = 2\nD.field\n"
                )
            ],
            "field"
        ),
        r#"From lib.py:2:5, main.py:3:5, main.py:4:3:
lib.py:2:     renamed: int = 1
main.py:3:     renamed = 2
main.py:4: B.renamed

From main.py:6:5, main.py:7:3:
main.py:6:     renamed = 2
main.py:7: D.renamed
"#,
    );
    assert_eq!(
        rename_from_each_occurrence(
            &[(
                "main.py",
                &main.replace(
                    "from lib import A\n",
                    "class A:\n    def method(self): pass\n"
                )
            )],
            "method"
        ),
        r#"From main.py:2:9, main.py:4:9, main.py:5:5, main.py:7:9, main.py:8:5:
main.py:2:     def renamed(self): pass
main.py:4:     def renamed(self): pass
main.py:5: B().renamed()
main.py:7:     def renamed(self): pass
main.py:8: C().renamed()

From main.py:10:9, main.py:11:5:
main.py:10:     def renamed(self): pass
main.py:11: D().renamed()
"#,
    );
}

/// The base declaration has a stub, so a rename from the override must rename the base declaration
/// in the source and in the stub.
#[test]
fn test_rename_override_of_member_with_stub() {
    assert_eq!(
        rename_from_each_occurrence(
            &[
                ("lib.py", "class A:\n    def m(self): pass\n"),
                ("lib.pyi", "class A:\n    def m(self) -> None: ...\n"),
                (
                    "main.py",
                    "from lib import A\nclass B(A):\n    def m(self): pass\nB().m()\n"
                )
            ],
            "m"
        ),
        r#"From lib.py:2:9, lib.pyi:2:9, main.py:3:9, main.py:4:5:
lib.py:2:     def renamed(self): pass
lib.pyi:2:     def renamed(self) -> None: ...
main.py:3:     def renamed(self): pass
main.py:4: B().renamed()
"#,
    );
}

/// `B.m` overrides both `A1.m` and `A2.m`, so rename from any of the three must rename all three.
// Bug: rename from `A1.m` or `A2.m` misses the other base.
#[test]
fn test_rename_override_of_two_bases() {
    let main = "class A1:\n    def m(self): pass\nclass A2:\n    def m(self): pass\nclass B(A1, A2):\n    def m(self): pass\nB().m()\n";
    assert_eq!(
        rename_from_each_occurrence(&[("main.py", main)], "m"),
        r#"From main.py:2:9:
main.py:2:     def renamed(self): pass
main.py:6:     def renamed(self): pass
main.py:7: B().renamed()

From main.py:4:9:
main.py:4:     def renamed(self): pass
main.py:6:     def renamed(self): pass
main.py:7: B().renamed()

From main.py:6:9, main.py:7:5:
main.py:2:     def renamed(self): pass
main.py:4:     def renamed(self): pass
main.py:6:     def renamed(self): pass
main.py:7: B().renamed()
"#,
    );
}

/// Rename cannot edit a bundled stub, so it must refuse to rename a member of a bundled class, such
/// as `dict.keys`, and an override of one, such as `B.keys`. It also refuses `B.__repr__`, because it
/// is a dunder name.
#[test]
fn test_rename_override_of_bundled_member() {
    let main = "class B(dict):\n    def keys(self): return super().keys()\n    def __repr__(self) -> str: return ''\nB().keys()\nB().__repr__()\n{}.keys()\nobject().__repr__()\n";
    assert_eq!(
        rename_from_each_occurrence(&[("main.py", main)], "keys"),
        r#"From main.py:2:9 (prepare rename refused), main.py:4:5 (prepare rename refused):
Cannot rename `keys`: it overrides `dict.keys`, which is outside the project

From main.py:2:36 (prepare rename refused), main.py:6:4 (prepare rename refused):
Third-party symbols cannot be renamed
"#,
    );
    assert_eq!(
        rename_from_each_occurrence(&[("main.py", main)], "__repr__"),
        r#"From main.py:3:9 (prepare rename refused), main.py:5:5 (prepare rename refused), main.py:7:10 (prepare rename refused):
Cannot rename `__repr__`: Python looks up dunder names by name
"#,
    );
}

/// Python looks up a dunder name by name, so rename refuses it, whether it overrides a member of
/// `object`, such as `__init__`, or nothing, such as `__set_name__`, the dataclass `__post_init__`,
/// and a module `__getattr__`. A plain name, such as `m`, and a private name, such as `__p`, are
/// renamed.
#[test]
fn test_rename_dunder_name() {
    let main = "from dataclasses import dataclass\nclass A:\n    def __init__(self) -> None: pass\n    def __set_name__(self, owner: type, name: str) -> None: pass\n    def __p(self) -> None: self.__p()\n    def m(self) -> None: pass\n@dataclass\nclass D:\n    def __post_init__(self) -> None: pass\ndef __getattr__(name: str) -> int: return 0\nA().__init__()\nA().__set_name__(A, '')\nD().__post_init__()\n__getattr__('')\nA().m()\n";
    let report = [
        "__init__",
        "__set_name__",
        "__post_init__",
        "__getattr__",
        "__p",
        "m",
    ]
    .map(|name| rename_from_each_occurrence(&[("main.py", main)], name))
    .join("\n");
    assert_eq!(
        report,
        r#"From main.py:3:9 (prepare rename refused), main.py:11:5 (prepare rename refused):
Cannot rename `__init__`: Python looks up dunder names by name

From main.py:4:9 (prepare rename refused), main.py:12:5 (prepare rename refused):
Cannot rename `__set_name__`: Python looks up dunder names by name

From main.py:9:9 (prepare rename refused), main.py:13:5 (prepare rename refused):
Cannot rename `__post_init__`: Python looks up dunder names by name

From main.py:10:5 (prepare rename refused), main.py:14:1 (prepare rename refused):
Cannot rename `__getattr__`: Python looks up dunder names by name

From main.py:5:9, main.py:5:33:
main.py:5:     def renamed(self) -> None: self.renamed()

From main.py:6:9, main.py:15:5:
main.py:6:     def renamed(self) -> None: pass
main.py:15: A().renamed()
"#,
    );
}

/// A member that overrides a member of a library in site-packages, used from another file. Rename
/// cannot edit the library, so it must refuse to rename the override, or the override would stop
/// overriding the library member.
// Bug: prepare rename from `main.py` does not see the library member, because only the file of the
// occurrence is checked and `model.py` keeps no answers.
#[test]
fn test_rename_override_of_third_party_member() {
    assert_eq!(
        rename_from_each_occurrence(
            &[
                (
                    "site-packages/nn.py",
                    "class Module:\n    def forward(self): pass\n"
                ),
                (
                    "model.py",
                    "from nn import Module\nclass Model(Module):\n    def forward(self): pass\n"
                ),
                ("main.py", "from model import Model\nModel().forward()\n")
            ],
            "forward"
        ),
        r#"From site-packages/nn.py:2:9 (prepare rename refused):
Third-party symbols cannot be renamed

From model.py:3:9 (prepare rename refused):
Cannot rename `forward`: it overrides `Module.forward`, which is outside the project

From main.py:2:9:
main.py:2: Model().renamed()
model.py:3:     def renamed(self): pass
"#,
    );
}

/// Every binding of a name in one function scope is the same variable, the parameter included, so
/// rename from any of them renames all of them and every read.
#[test]
fn test_rename_reassigned_parameter() {
    assert_eq!(
        rename_from_each_occurrence(
            &[(
                "main.py",
                "def foo(bar, c):\n    if c:\n        bar = 0\n    return bar\n"
            )],
            "bar"
        ),
        r#"From main.py:1:9, main.py:3:9, main.py:4:12:
main.py:1: def foo(renamed, c):
main.py:3:         renamed = 0
main.py:4:     return renamed
"#,
    );
}

#[test]
fn test_rename_reassigned_lambda_parameter() {
    assert_eq!(
        rename_from_each_occurrence(
            &[(
                "main.py",
                "foo = lambda bar, c: [(bar := 0) if c else 1, bar]\n"
            )],
            "bar"
        ),
        r#"From main.py:1:14, main.py:1:24, main.py:1:47:
main.py:1: foo = lambda renamed, c: [(renamed := 0) if c else 1, renamed]
"#,
    );
}

#[test]
fn test_rename_parameter_only_read() {
    assert_eq!(
        rename_from_each_occurrence(&[("main.py", "def foo(bar):\n    return bar\n")], "bar"),
        r#"From main.py:1:9, main.py:2:12:
main.py:1: def foo(renamed):
main.py:2:     return renamed
"#,
    );
}

/// A nested function that reads a reassigned parameter reads the same variable.
#[test]
fn test_rename_reassigned_parameter_read_in_closure() {
    assert_eq!(
        rename_from_each_occurrence(
            &[(
                "main.py",
                "def foo(bar, c):\n    if c:\n        bar = 0\n    def baz():\n        return bar\n    return baz\n"
            )],
            "bar"
        ),
        r#"From main.py:1:9, main.py:3:9, main.py:5:16:
main.py:1: def foo(renamed, c):
main.py:3:         renamed = 0
main.py:5:         return renamed
"#,
    );
}

/// A `nonlocal` declaration of a parameter makes the nested function's assignment one variable
/// with the parameter.
#[test]
fn test_rename_parameter_assigned_through_nonlocal() {
    assert_eq!(
        rename_from_each_occurrence(
            &[(
                "main.py",
                "def foo(bar):\n    def baz():\n        nonlocal bar\n        bar = 1\n    baz()\n    return bar\n"
            )],
            "bar"
        ),
        r#"From main.py:1:9, main.py:3:18, main.py:4:9, main.py:6:12:
main.py:1: def foo(renamed):
main.py:3:         nonlocal renamed
main.py:4:         renamed = 1
main.py:6:     return renamed
"#,
    );
}

// A lambda's defaults are evaluated where the lambda is created, so their reads of a name are its
// references there.
#[test]
fn test_rename_a_name_read_in_a_lambda_default() {
    assert_eq!(
        rename_from_each_occurrence(
            &[("main.py", "foo = 1\nf = lambda p=foo: p\nprint(foo)\n")],
            "foo"
        ),
        r#"From main.py:1:1, main.py:2:14, main.py:3:7:
main.py:1: renamed = 1
main.py:2: f = lambda p=renamed: p
main.py:3: print(renamed)
"#,
    );
}

// An attribute access in a lambda default is a reference of the attribute.
#[test]
fn test_rename_an_attribute_read_in_a_lambda_default() {
    assert_eq!(
        rename_from_each_occurrence(
            &[(
                "main.py",
                "class C:\n    bar: int = 1\nfoo = C()\nf = lambda p=foo.bar: p\nprint(foo.bar)\n",
            )],
            "bar"
        ),
        r#"From main.py:2:5, main.py:4:18, main.py:5:11:
main.py:2:     renamed: int = 1
main.py:4: f = lambda p=foo.renamed: p
main.py:5: print(foo.renamed)
"#,
    );
}

// A keyword argument of a call in a lambda default is a reference of the parameter.
#[test]
fn test_rename_a_parameter_passed_by_keyword_in_a_lambda_default() {
    assert_eq!(
        rename_from_each_occurrence(
            &[(
                "main.py",
                "def foo(bar: int) -> int:\n    return bar\nf = lambda p=foo(bar=1): p\n",
            )],
            "bar"
        ),
        r#"From main.py:1:9, main.py:2:12, main.py:3:18:
main.py:1: def foo(renamed: int) -> int:
main.py:2:     return renamed
main.py:3: f = lambda p=foo(renamed=1): p
"#,
    );
}

// Bug: rename should refuse here. A read in a class body after an `if` that sets the name in the
// class on one branch reads the class's binding or, where the `if` does not set it, the module's,
// so renaming either binding alone leaves a path where the read raises `NameError`. Find-references
// lists the read for both bindings, and rename leaves it to the class's binding, which
// go-to-definition goes to: renaming the module's binding together with the read would make the
// read find the module's binding where the class sets the name.
#[test]
fn test_rename_a_name_that_a_class_body_may_read_from_the_module() {
    assert_eq!(
        rename_from_each_occurrence(
            &[(
                "main.py",
                "def c() -> bool: ...\nfoo = 0\nclass C:\n    if c():\n        foo = 1\n    print(foo)\nprint(foo)\n",
            )],
            "foo"
        ),
        r#"From main.py:2:1, main.py:7:7:
main.py:2: renamed = 0
main.py:7: print(renamed)

From main.py:5:9, main.py:6:11:
main.py:5:         renamed = 1
main.py:6:     print(renamed)
"#,
    );
}

// A pytest fixture, the parameters that request it and their reads in the tests are one set of
// references: rename gives the same edits from each of them.
#[test]
fn test_rename_a_pytest_fixture_from_each_of_its_references() {
    assert_eq!(
        rename_from_each_occurrence(
            &[
                ("pytest.py", "def fixture(f): return f\n"),
                (
                    "test_main.py",
                    "import pytest\n@pytest.fixture\ndef foo() -> int:\n    return 1\ndef test_bar(foo: int) -> None:\n    print(foo)\ndef test_baz(foo: int) -> None:\n    assert foo\n",
                ),
            ],
            "foo"
        ),
        r#"From test_main.py:3:5, test_main.py:5:14, test_main.py:6:11, test_main.py:7:14, test_main.py:8:12:
test_main.py:3: def renamed() -> int:
test_main.py:5: def test_bar(renamed: int) -> None:
test_main.py:6:     print(renamed)
test_main.py:7: def test_baz(renamed: int) -> None:
test_main.py:8:     assert renamed
"#,
    );
}

// A module can assign the name of a pytest fixture too, so the fixture is one of several definitions
// of one variable.
#[test]
fn test_rename_a_pytest_fixture_whose_name_the_module_also_assigns() {
    assert_eq!(
        rename_from_each_occurrence(
            &[
                ("pytest.py", "def fixture(f): return f\n"),
                (
                    "test_main.py",
                    "import pytest\nfoo = 1\nprint(foo)\n@pytest.fixture\ndef foo() -> int:\n    return 1\ndef test_bar(foo: int) -> None:\n    print(foo)\n",
                ),
            ],
            "foo"
        ),
        r#"From test_main.py:2:1, test_main.py:3:7, test_main.py:5:5, test_main.py:7:14, test_main.py:8:11:
test_main.py:2: renamed = 1
test_main.py:3: print(renamed)
test_main.py:5: def renamed() -> int:
test_main.py:7: def test_bar(renamed: int) -> None:
test_main.py:8:     print(renamed)
"#,
    );
}

// A parametrized test gets the value of its parameter from the decorator, not from the pytest fixture
// with that name.
// Bug: rename from the parameter leaves the name in the decorator.
#[test]
fn test_rename_a_pytest_fixture_that_a_parametrized_test_does_not_request() {
    assert_eq!(
        rename_from_each_occurrence(
            &[
                ("pytest.py", "def fixture(f): return f\n"),
                (
                    "test_main.py",
                    "import pytest\n@pytest.fixture\ndef foo() -> int:\n    return 1\n@pytest.mark.parametrize('foo', [1, 2])\ndef test_bar(foo: int) -> None:\n    print(foo)\ndef test_baz(foo: int) -> None:\n    print(foo)\n",
                ),
            ],
            "foo"
        ),
        r#"From test_main.py:3:5, test_main.py:8:14, test_main.py:9:11:
test_main.py:3: def renamed() -> int:
test_main.py:8: def test_baz(renamed: int) -> None:
test_main.py:9:     print(renamed)

From test_main.py:5:27 (prepare rename refused):
No definition

From test_main.py:6:14, test_main.py:7:11:
test_main.py:6: def test_bar(renamed: int) -> None:
test_main.py:7:     print(renamed)
"#,
    );
}

// A pytest fixture that requests its own name gets the fixture that it overrides, as one in a conftest
// file, so its parameter is not a reference of the fixture itself.
#[test]
fn test_rename_a_pytest_fixture_that_requests_the_one_it_overrides() {
    assert_eq!(
        rename_from_each_occurrence(
            &[
                ("pytest.py", "def fixture(f): return f\n"),
                (
                    "conftest.py",
                    "import pytest\n@pytest.fixture\ndef foo() -> int:\n    return 1\n",
                ),
                (
                    "test_main.py",
                    "import pytest\n@pytest.fixture\ndef foo(foo: int) -> int:\n    return foo + 1\ndef test_bar(foo: int) -> None:\n    print(foo)\n",
                ),
            ],
            "foo"
        ),
        r#"From conftest.py:3:5:
conftest.py:3: def renamed() -> int:

From test_main.py:3:5, test_main.py:5:14, test_main.py:6:11:
test_main.py:3: def renamed(foo: int) -> int:
test_main.py:5: def test_bar(renamed: int) -> None:
test_main.py:6:     print(renamed)

From test_main.py:3:9, test_main.py:4:12:
test_main.py:3: def foo(renamed: int) -> int:
test_main.py:4:     return renamed + 1
"#,
    );
}

// References and rename find the parameters of tests that are directly in the module or in a class.
// Bug: a parameter of another test, as under an `if`, requests the fixture too, but it is renamed
// only with its own reads, and not at all from the parameter itself.
#[test]
fn test_rename_a_pytest_fixture_that_a_test_under_an_if_requests() {
    assert_eq!(
        rename_from_each_occurrence(
            &[
                ("pytest.py", "def fixture(f): return f\n"),
                (
                    "test_main.py",
                    "import pytest\n@pytest.fixture\ndef foo() -> int:\n    return 1\nif input():\n    def test_bar(foo: int) -> None:\n        print(foo)\n",
                ),
            ],
            "foo"
        ),
        r#"From test_main.py:3:5, test_main.py:6:18:
test_main.py:3: def renamed() -> int:

From test_main.py:7:15:
test_main.py:6:     def test_bar(renamed: int) -> None:
test_main.py:7:         print(renamed)
"#,
    );
}

// A test can assign to the parameter that requests a pytest fixture, which stays the same variable, also
// if its name is that of a constant.
#[test]
fn test_rename_a_pytest_fixture_whose_parameter_a_test_assigns() {
    for name in ["foo", "FOO"] {
        let fixtures = format!(
            "import pytest\n@pytest.fixture\ndef {name}() -> int:\n    return 1\ndef test_bar({name}: int) -> None:\n    {name} = {name} + 1\n    print({name})\n"
        );
        let other = format!("from fixtures import {name}\n");
        assert_eq!(
            rename_from_each_occurrence(
                &[
                    ("pytest.py", "def fixture(f): return f\n"),
                    ("fixtures.py", &fixtures),
                    ("other.py", &other),
                ],
                name
            ),
            r#"From fixtures.py:3:5, fixtures.py:5:14, fixtures.py:6:5, fixtures.py:6:11, fixtures.py:7:11, other.py:1:22:
fixtures.py:3: def renamed() -> int:
fixtures.py:5: def test_bar(renamed: int) -> None:
fixtures.py:6:     renamed = renamed + 1
fixtures.py:7:     print(renamed)
other.py:1: from fixtures import renamed
"#,
        );
    }
}

// Rename from a parameter or a read in the fixture's file changes the imports of the fixture too.
// Bug: a parameter in another file that requests the fixture through an import keeps the old name, so
// pytest does not find the fixture there.
#[test]
fn test_rename_a_pytest_fixture_that_another_file_imports() {
    assert_eq!(
        rename_from_each_occurrence(
            &[
                ("pytest.py", "def fixture(f): return f\n"),
                (
                    "fixtures.py",
                    "import pytest\n@pytest.fixture\ndef foo() -> int:\n    return 1\n@pytest.fixture\ndef bar(foo: int) -> int:\n    return foo + 1\n",
                ),
                (
                    "test_main.py",
                    "from fixtures import bar, foo\ndef test_baz(foo: int, bar: int) -> None:\n    print(foo)\n",
                ),
            ],
            "foo"
        ),
        r#"From fixtures.py:3:5, fixtures.py:6:9, fixtures.py:7:12, test_main.py:1:27:
fixtures.py:3: def renamed() -> int:
fixtures.py:6: def bar(renamed: int) -> int:
fixtures.py:7:     return renamed + 1
test_main.py:1: from fixtures import bar, renamed

From test_main.py:2:14, test_main.py:3:11:
test_main.py:2: def test_baz(renamed: int, bar: int) -> None:
test_main.py:3:     print(renamed)
"#,
    );
}

// A call that passes a parameter by its name changes with the fixture that the parameter requests.
// Bug: a call in another file keeps the old name.
#[test]
fn test_rename_a_pytest_fixture_whose_parameter_a_call_names() {
    assert_eq!(
        rename_from_each_occurrence(
            &[
                ("pytest.py", "def fixture(f): return f\n"),
                (
                    "test_main.py",
                    "import pytest\n@pytest.fixture\ndef foo() -> int:\n    return 1\ndef test_bar(foo: int) -> None:\n    print(foo)\ndef test_baz() -> None:\n    test_bar(foo=2)\n",
                ),
                (
                    "other.py",
                    "from test_main import test_bar\ntest_bar(foo=3)\n",
                ),
            ],
            "foo"
        ),
        r#"From test_main.py:3:5, test_main.py:5:14, test_main.py:6:11, test_main.py:8:14, other.py:2:10:
test_main.py:3: def renamed() -> int:
test_main.py:5: def test_bar(renamed: int) -> None:
test_main.py:6:     print(renamed)
test_main.py:8:     test_bar(renamed=2)
"#,
    );
}

// References and rename look for a parameter's fixture in the test's own module, without
// following conftest files, so a fixture in a conftest file is not renamed with the parameters that
// request it.
#[test]
fn test_rename_a_pytest_fixture_from_a_conftest_file() {
    assert_eq!(
        rename_from_each_occurrence(
            &[
                ("pytest.py", "def fixture(f): return f\n"),
                (
                    "conftest.py",
                    "import pytest\n@pytest.fixture\ndef foo() -> int:\n    return 1\n",
                ),
                (
                    "test_main.py",
                    "def test_bar(foo: int) -> None:\n    print(foo)\n",
                ),
            ],
            "foo"
        ),
        r#"From conftest.py:3:5:
conftest.py:3: def renamed() -> int:

From test_main.py:1:14, test_main.py:2:11:
test_main.py:1: def test_bar(renamed: int) -> None:
test_main.py:2:     print(renamed)
"#,
    );
}

// A fixture that a test class defines overrides the module's fixture of the same name for the
// tests of the class.
#[test]
fn test_rename_a_pytest_fixture_overridden_in_a_test_class() {
    assert_eq!(
        rename_from_each_occurrence(
            &[
                ("pytest.py", "def fixture(f): return f\n"),
                (
                    "test_main.py",
                    "import pytest\n@pytest.fixture\ndef foo() -> int:\n    return 1\nclass TestBar:\n    @pytest.fixture\n    def foo(self) -> int:\n        return 2\n    def test_baz(self, foo: int) -> None:\n        print(foo)\ndef test_qux(foo: int) -> None:\n    print(foo)\n",
                ),
            ],
            "foo"
        ),
        r#"From test_main.py:3:5, test_main.py:11:14, test_main.py:12:11:
test_main.py:3: def renamed() -> int:
test_main.py:11: def test_qux(renamed: int) -> None:
test_main.py:12:     print(renamed)

From test_main.py:7:9, test_main.py:9:24, test_main.py:10:15:
test_main.py:7:     def renamed(self) -> int:
test_main.py:9:     def test_baz(self, renamed: int) -> None:
test_main.py:10:         print(renamed)
"#,
    );
}
