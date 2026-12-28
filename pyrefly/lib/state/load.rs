/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Instant;

use anyhow::anyhow;
use dupe::Dupe;
use dupe::OptionDupedExt;
use pyrefly_config::error_kind::ErrorKind;
use pyrefly_python::module::Module;
use pyrefly_python::module_key::ModuleKey;
use pyrefly_python::module_path::ModulePath;
use pyrefly_python::module_path::ModulePathDetails;
use pyrefly_util::fs_anyhow;
use ruff_notebook::Notebook;
use ruff_text_size::TextRange;

use crate::error::collector::ErrorCollector;
use crate::error::collector::ModuleDiagnostics;
use crate::error::style::ErrorStyle;
use crate::module::bundled::BundledStub;
use crate::module::third_party::get_bundled_third_party;
use crate::module::typeshed::typeshed;
use crate::module::typeshed_third_party::typeshed_third_party;
use crate::state::memory::MemoryFilesLookup;
use crate::state::notebook::LspNotebook;
use crate::state::state::TransactionTimingCounters;

#[derive(Clone, Dupe, Debug, Eq, PartialEq)]
pub enum FileContents {
    Source(Arc<String>),
    /// IPython source that is not divided into cells, such as the input of a console.
    IPython(Arc<String>),
    Notebook(Arc<Notebook>),
}

impl FileContents {
    pub fn from_source(source: String) -> Self {
        Self::Source(Arc::new(source))
    }
}

/// This is the representation of files in the language server
/// It can be converted to `FileContents`
#[derive(Clone, Dupe, Debug, Eq, PartialEq)]
pub(crate) enum LspFile {
    Source {
        contents: Arc<String>,
        language_id: Arc<str>,
        /// Whether to parse `contents` as IPython rather than plain Python.
        is_ipython: bool,
    },
    Notebook(Arc<LspNotebook>),
}

impl LspFile {
    #[cfg(test)]
    pub(crate) fn get_string(&self) -> &str {
        match self {
            Self::Source { contents, .. } => contents.as_str(),
            Self::Notebook(notebook) => notebook.ruff_notebook().source_code(),
        }
    }

    pub(crate) fn from_source(source: String, language_id: String, is_ipython: bool) -> Self {
        Self::Source {
            contents: Arc::new(source),
            language_id: language_id.into(),
            is_ipython,
        }
    }

    pub(crate) fn to_file_contents(&self) -> FileContents {
        match self {
            Self::Source {
                contents,
                is_ipython: true,
                ..
            } => FileContents::IPython(Arc::clone(contents)),
            Self::Source {
                contents,
                is_ipython: false,
                ..
            } => FileContents::Source(Arc::clone(contents)),
            Self::Notebook(notebook) => {
                FileContents::Notebook(Arc::clone(notebook.ruff_notebook()))
            }
        }
    }
}

/// The result of loading a module, including its module data and immutable load diagnostics.
#[derive(Debug)]
pub struct Load {
    pub(crate) load_errors: ModuleDiagnostics,
    pub(crate) error_style: ErrorStyle,
    pub(crate) module_info: Module,
}

impl Load {
    /// Return the code for this module, optional notebook cell mapping, and whether there was an error while loading (a self-error).
    pub(crate) fn load_from_path(
        path: &ModulePath,
        memory_lookup: &MemoryFilesLookup,
        timing: Option<&TransactionTimingCounters>,
    ) -> (FileContents, Option<anyhow::Error>) {
        let res = match path.details() {
            ModulePathDetails::FileSystem(path) => Self::load_from_filesystem(path, timing),
            ModulePathDetails::Namespace(_) => Ok(FileContents::from_source("".to_owned())),
            ModulePathDetails::Memory(path) => memory_lookup
                .get(path)
                .duped()
                .as_deref()
                .duped()
                .ok_or_else(|| anyhow!("memory path not found")),
            ModulePathDetails::BundledTypeshed(path) => typeshed().and_then(|x| {
                x.load(path)
                    .ok_or_else(|| anyhow!("bundled typeshed problem"))
                    .map(FileContents::Source)
            }),
            ModulePathDetails::BundledTypeshedThirdParty(path) => {
                typeshed_third_party().and_then(|x| {
                    x.load(path)
                        .ok_or_else(|| anyhow!("bundled typeshed third party problem"))
                        .map(FileContents::Source)
                })
            }
            ModulePathDetails::BundledThirdParty(path) => get_bundled_third_party().and_then(|x| {
                x.load(path)
                    .ok_or_else(|| anyhow!("bundled third party problem"))
                    .map(FileContents::Source)
            }),
        };
        match res {
            Err(err) => (FileContents::from_source(String::new()), Some(err)),
            Ok(file_contents) => (file_contents, None),
        }
    }

    /// Load from filesystem, handling both regular Python files and Jupyter notebooks.
    /// Returns the code and optional notebook.
    fn load_from_filesystem(
        path: &Path,
        timing: Option<&TransactionTimingCounters>,
    ) -> anyhow::Result<FileContents> {
        let content = {
            let start = Instant::now();
            let result = fs_anyhow::read_to_string(path);
            if let Some(t) = timing {
                let elapsed_ns = start.elapsed().as_nanos() as u64;
                t.total_read_count.fetch_add(1, Ordering::Relaxed);
                if elapsed_ns > 1_000_000 {
                    t.slow_read_count.fetch_add(1, Ordering::Relaxed);
                    t.slow_read_ns.fetch_add(elapsed_ns, Ordering::Relaxed);
                }
            }
            result?
        };

        // Check if this is a Jupyter notebook by file extension
        if path.extension().and_then(|s| s.to_str()) == Some("ipynb") {
            // Extract Python code from the notebook
            let notebook = Notebook::from_source_code(&content)?;
            Ok(FileContents::Notebook(Arc::new(notebook)))
        } else {
            // Regular Python file
            Ok(FileContents::from_source(content))
        }
    }

    pub(crate) fn load_from_data(
        key: ModuleKey,
        error_style: ErrorStyle,
        file_contents: FileContents,
        self_error: Option<anyhow::Error>,
    ) -> Self {
        let module_info = match file_contents {
            FileContents::Source(code) => Module::from_key(key, code),
            FileContents::IPython(code) => Module::ipython_from_key(key, code),
            FileContents::Notebook(notebook) => Module::notebook_from_key(key, notebook),
        };
        let load_errors = ErrorCollector::new(module_info.dupe(), error_style);
        if let Some(err) = self_error {
            load_errors
                .error_builder(
                    TextRange::default(),
                    ErrorKind::MissingImport,
                    format!(
                        "Failed to load `{}` from `{}`, got {err:#}",
                        module_info.name(),
                        module_info.path()
                    ),
                )
                .emit();
        }
        let load_errors = load_errors.finish();
        Self {
            load_errors,
            error_style,
            module_info,
        }
    }
}
