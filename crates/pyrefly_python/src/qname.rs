/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! A qualified name - name plus its location.

use std::fmt;
use std::fmt::Debug;
use std::fmt::Display;

use ruff_python_ast::Identifier;
use ruff_python_ast::name::Name;
use ruff_text_size::TextRange;

use crate::module::Module;
use crate::module_name::ModuleName;
use crate::module_path::ModulePath;
use crate::nesting_context::NestingContext;
/// A name, plus where it is defined. It has no equality, hashing or ordering: it holds its
/// identifier's range, which an edit that only moves code changes, so code identifies a definition
/// by its id and uses a `QName` only to name and locate it.
#[derive(Clone)]
pub struct QName {
    name: Identifier,
    parent: NestingContext,
    module: Module,
}

impl Debug for QName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("QName")
            .field("name", &self.name)
            .field("parent", &self.parent)
            // The full details of Module are pretty boring in most cases,
            // and we only cache it so we can defer expanding the range.
            // Therefore, shorten the Debug output, as Module is pretty big.
            .field("module", &self.module.name())
            .field("path", &self.module.path())
            .finish()
    }
}

impl Display for QName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.fmt_with_location(f)
    }
}

impl QName {
    pub fn new(name: Identifier, parent: NestingContext, module: Module) -> Self {
        Self {
            name,
            parent,
            module,
        }
    }

    pub fn id(&self) -> &Name {
        &self.name.id
    }

    pub fn range(&self) -> TextRange {
        self.name.range
    }

    pub fn parent(&self) -> &NestingContext {
        &self.parent
    }

    pub fn module(&self) -> &Module {
        &self.module
    }

    pub fn module_name(&self) -> ModuleName {
        self.module.name()
    }

    pub fn module_path(&self) -> &ModulePath {
        self.module.path()
    }

    pub fn fmt_name(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.parent().is_toplevel() {
            write!(f, "{}", self.name)
        } else {
            write!(f, "{}", self.module().display(self.parent()))?;
            write!(f, ".{}", self.name)
        }
    }

    /// The qualified name relative to its module (e.g. `Outer.Inner`).
    pub fn name_relative_to_module(&self) -> String {
        struct Adapter<'a>(&'a QName);
        impl Display for Adapter<'_> {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                self.0.fmt_name(f)
            }
        }
        Adapter(self).to_string()
    }

    pub fn fmt_with_module(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.module_name())?;
        if !self.parent().is_toplevel() {
            write!(f, ".{}", self.module().display(self.parent()))?;
        }
        write!(f, ".{}", self.name)
    }

    /// The module-qualified dotted name (e.g. `module.Outer.Inner`), including
    /// all enclosing classes but no location suffix.
    pub fn module_qualified_name(&self) -> String {
        struct Adapter<'a>(&'a QName);
        impl Display for Adapter<'_> {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                self.0.fmt_with_module(f)
            }
        }
        Adapter(self).to_string()
    }

    pub(crate) fn fmt_with_location(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.module_name())?;
        if !self.parent().is_toplevel() {
            write!(f, ".{}", self.module().display(self.parent()))?;
        }
        write!(
            f,
            ".{}@{}",
            self.name,
            self.module.display_range(self.name.range)
        )
    }
}
