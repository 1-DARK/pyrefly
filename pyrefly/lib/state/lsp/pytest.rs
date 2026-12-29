/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::collections::HashSet;
use std::iter::once;
use std::iter::once_with;

use pyrefly_build::handle::Handle;
use pyrefly_config::config::ConfigSource;
use pyrefly_python::ast::Ast;
use pyrefly_python::docstring::DocRanges;
use pyrefly_python::module_name::ModuleName;
use pyrefly_python::module_name::ModuleNameWithKind;
use pyrefly_python::module_path::ModulePath;
use pyrefly_python::symbol_kind::SymbolKind;
use ruff_python_ast::AnyNodeRef;
use ruff_python_ast::Identifier;
use ruff_python_ast::name::Name;
use ruff_text_size::TextRange;
use vec1::Vec1;

use crate::state::lsp::DefinitionMetadata;
use crate::state::lsp::FindDefinitionItemWithDocstring;
use crate::state::lsp::FindPreference;
use crate::state::lsp::binding_at;
use crate::state::pytest::find_pytest_fixture_definitions_for_parameter;
use crate::state::pytest::find_pytest_fixture_parameter_references;
use crate::state::pytest::is_directly_parametrized;
use crate::state::pytest::is_pytest_fixture_parameter_context;
use crate::state::state::Transaction;

pub(crate) fn pytest_conftest_handles(
    transaction: &Transaction<'_>,
    handle: &Handle,
    preference: FindPreference,
) -> Vec<Handle> {
    let module_path = handle.path();
    let Some(mut dir) = module_path.as_path().parent() else {
        return Vec::new();
    };
    let config = transaction.get_config(handle);
    let root = config
        .as_ref()
        .and_then(|config| match &config.source {
            ConfigSource::Synthetic(root) => root.as_deref(),
            source => source.root_from_file(),
        })
        .filter(|root| dir.starts_with(root));
    let filenames = if preference.prefer_pyi {
        ["conftest.pyi", "conftest.py"]
    } else {
        ["conftest.py", "conftest.pyi"]
    };
    let mut handles = Vec::new();
    loop {
        for filename in filenames {
            let path = dir.join(filename);
            let memory_path = ModulePath::memory(path.clone());
            let memory_config = transaction.config_finder().python_file(
                ModuleNameWithKind::guaranteed(ModuleName::unknown()),
                &memory_path,
            );
            let memory_handle = memory_config.handle_from_module_path(memory_path);
            if transaction.get_module_info(&memory_handle).is_some() {
                handles.push(memory_handle);
            } else if path.exists() {
                let filesystem_path = ModulePath::filesystem(path);
                let filesystem_config = transaction.config_finder().python_file(
                    ModuleNameWithKind::guaranteed(ModuleName::unknown()),
                    &filesystem_path,
                );
                handles.push(filesystem_config.handle_from_module_path(filesystem_path));
            }
        }
        if Some(dir) == root {
            break;
        }
        let Some(parent) = dir.parent() else {
            break;
        };
        dir = parent;
    }
    handles
}

impl<'a> Transaction<'a> {
    /// Resolve a pytest fixture parameter to the fixture functions that can provide it.
    ///
    /// This runs during definition lookup. The common non-pytest path is cheap because we first
    /// require either a pytest fixture function or a test-named function.
    pub(crate) fn pytest_fixture_definitions_for_parameter(
        &self,
        handle: &Handle,
        identifier: &Identifier,
        covering_nodes: &[AnyNodeRef],
        preference: FindPreference,
    ) -> Option<Vec1<FindDefinitionItemWithDocstring>> {
        let mod_module = self.get_ast(handle)?;
        let answers = self.get_answers(handle)?;
        let bindings = answers.bindings();
        if !is_pytest_fixture_parameter_context(bindings, covering_nodes, identifier)
            || is_directly_parametrized(&mod_module, covering_nodes, identifier.id())
        {
            return None;
        }
        let enclosing_function_range = covering_nodes
            .iter()
            .find_map(|node| match node {
                AnyNodeRef::StmtFunctionDef(function) => Some(function.name.range),
                _ => None,
            })
            .expect("pytest parameter context requires an enclosing function");
        let matches = find_pytest_fixture_definitions_for_parameter(
            mod_module.as_ref(),
            bindings,
            identifier,
            covering_nodes,
        );
        let module_info = self.get_module_info(handle)?;
        let mut definitions: Vec<_> = matches
            .into_iter()
            // A fixture that requests its own name gets the one that it overrides.
            .filter(|fixture| fixture.range != enclosing_function_range)
            .map(|fixture| FindDefinitionItemWithDocstring {
                metadata: DefinitionMetadata::Variable(Some(SymbolKind::Function)),
                definition_range: fixture.range,
                module: module_info.clone(),
                doc_ranges: DocRanges::of_docstring(fixture.docstring_range),
                display_name: Some(fixture.name.as_str().to_owned()),
            })
            .collect();
        if definitions.is_empty() && preference.follow_pytest_conftest {
            let requesting_fixture_name = self
                .get_exports_data(handle)
                .pytest_fixtures()
                .iter()
                .find(|fixture| {
                    fixture.range == enclosing_function_range
                        && fixture.fixture_name.as_ref().unwrap_or(&fixture.name) == identifier.id()
                })
                .map(|fixture| fixture.name.clone());
            let current_path = handle.path().as_path();
            // Module fixtures take precedence; discover conftests only after a local miss.
            let candidates = once(handle.clone())
                .chain(once_with(|| pytest_conftest_handles(self, handle, preference)).flatten());
            'fixtures: for fixture_handle in candidates {
                let mut target_handle = fixture_handle;
                let mut target_name = identifier.id.clone();
                let mut imported = false;
                let mut seen = HashSet::new();
                while seen.insert((target_handle.clone(), target_name.clone())) {
                    let exports = self.get_exports_data(&target_handle);
                    if let Some(fixture) = exports.pytest_fixtures().iter().find(|fixture| {
                        let target_path = target_handle.path().as_path();
                        let is_same_definition = fixture.range == enclosing_function_range
                            && target_path == current_path;
                        // The implementation and its stub denote the same module-level provider.
                        let is_paired_definition = requesting_fixture_name.as_ref()
                            == Some(&fixture.name)
                            && target_handle.path().style() != handle.path().style()
                            && target_path.parent() == current_path.parent()
                            && target_path.file_stem() == current_path.file_stem();
                        if is_same_definition || is_paired_definition {
                            return false;
                        }
                        if imported {
                            fixture.name == target_name
                                && fixture
                                    .fixture_name
                                    .as_ref()
                                    .is_none_or(|name| name == identifier.id())
                        } else {
                            fixture.fixture_name.as_ref().unwrap_or(&fixture.name)
                                == identifier.id()
                        }
                    }) {
                        let module = self
                            .get_module_info(&target_handle)
                            .expect("fixture module must be loaded after demanding export data");
                        definitions.push(FindDefinitionItemWithDocstring {
                            metadata: DefinitionMetadata::Variable(Some(SymbolKind::Function)),
                            definition_range: fixture.range,
                            module,
                            doc_ranges: DocRanges::of_docstring(fixture.docstring_range),
                            display_name: Some(fixture.name.as_str().to_owned()),
                        });
                        break 'fixtures;
                    }
                    let Some((module, name)) = exports.pytest_fixture_import(&target_name) else {
                        break;
                    };
                    let Some(import_handle) =
                        self.import_handle_with_preference(&target_handle, module, preference)
                    else {
                        break;
                    };
                    target_handle = import_handle;
                    target_name = name;
                    imported = true;
                }
            }
        }
        Vec1::try_from_vec(definitions).ok()
    }

    /// The pytest fixture that the definition at `range` requests, if it is a parameter that
    /// requests one, or an assignment to such a parameter in the body of the test. In references and
    /// rename, such a parameter stands for the fixture, so the fixture, the parameters that request
    /// it and their reads are one set of references. As go-to-definition at the parameter does with
    /// the preference of references and rename, this finds only a fixture of the parameter's module.
    /// A parameter can request several, as a fixture and its override, and the first of them is the
    /// one that the references of each start from.
    pub(crate) fn requested_pytest_fixture(
        &self,
        handle: &Handle,
        range: TextRange,
    ) -> Option<FindDefinitionItemWithDocstring> {
        let answers = self.get_answers(handle)?;
        let bindings = answers.bindings();
        // A module that does not import pytest has none.
        bindings.pytest_info()?;
        let name = Name::new(bindings.module().code_at(range));
        if !bindings.is_parameter_definition(binding_at(bindings, &name, range)?) {
            return None;
        }
        let range = self
            .canonical_reference_range(handle, range, false)
            .unwrap_or(range);
        let mod_module = self.get_ast(handle)?;
        let module_info = self.get_module_info(handle)?;
        let covering_nodes = Ast::locate_node(&mod_module, range.start());
        let identifier = Identifier::new(Name::new(module_info.code_at(range)), range);
        let fixtures = self.pytest_fixture_definitions_for_parameter(
            handle,
            &identifier,
            &covering_nodes,
            FindPreference::default(),
        )?;
        let fixture = fixtures.first();
        // The references of the fixture leave out a parameter of a test that is not directly in the
        // module or in a class, so such a parameter stands for itself.
        self.local_pytest_fixture_parameter_references(
            handle,
            &[fixture.definition_range],
            &identifier.id,
        )?
        .contains(&range)
        .then(|| fixture.clone())
    }

    /// Find local pytest test/fixture parameters that reference a fixture definition, which is one of
    /// `definition_ranges`.
    ///
    /// This is only used after the regular reference path has found a definition. Modules without
    /// pytest metadata return before walking the AST.
    pub(crate) fn local_pytest_fixture_parameter_references(
        &self,
        handle: &Handle,
        definition_ranges: &[TextRange],
        expected_name: &Name,
    ) -> Option<Vec<TextRange>> {
        let mod_module = self.get_ast(handle)?;
        let answers = self.get_answers(handle)?;
        let bindings = answers.bindings();
        find_pytest_fixture_parameter_references(
            mod_module.as_ref(),
            bindings,
            definition_ranges,
            expected_name,
        )
    }
}
