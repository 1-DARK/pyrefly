/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! Files marked `# pyrefly: partial`, which patch the module beneath them instead of replacing
//! it: shape-stub files and Pyrefly's typeshed overlays.

use pyrefly_config::error_kind::ErrorKind;
use pyrefly_python::ignore::is_partial_directive;
use pyrefly_python::ignore::preamble_end;
use pyrefly_python::module::Module;
use pyrefly_python::module_name::ModuleName;
use ruff_python_ast::Expr;
use ruff_python_ast::Identifier;
use ruff_python_ast::ModModule;
use ruff_python_ast::Stmt;
use ruff_python_ast::name::Name;
use ruff_python_ast::visitor::transformer::Transformer;
use ruff_python_ast::visitor::transformer::walk_body;
use ruff_python_ast::visitor::transformer::walk_stmt;

use crate::error::collector::ErrorCollector;
use crate::module::typeshed::typeshed;

/// The name with which a partial file imports the module beneath it.
const UPSTREAM_MODULE: &str = "__upstream__";

/// Whether the module with statements `body` is a partial file. Reports the
/// `# pyrefly: partial` directives that have no effect: those after the module's preamble (see
/// `preamble_end`), and those in a file that is neither a shape-stub file nor a typeshed overlay.
pub(crate) fn check_partial_directives(
    body: &[Stmt],
    module_info: &Module,
    errors: &ErrorCollector,
) -> bool {
    let preamble_end = preamble_end(body);
    let (name, path) = (module_info.name(), module_info.path());
    let mut is_partial = false;
    for range in module_info
        .ignore()
        .comment_ranges()
        .filter(|range| is_partial_directive(module_info.code_at(*range)))
    {
        let message = if preamble_end.is_some_and(|end| range.start() >= end) {
            "`# pyrefly: partial` must come before the first statement"
        } else if path.is_shape_stub(name)
            || typeshed().is_ok_and(|ts| ts.find_overlay(name).as_ref() == Some(path))
        {
            is_partial = true;
            continue;
        } else {
            "`# pyrefly: partial` is only supported in shape-stub packages"
        };
        errors
            .error_builder(range, ErrorKind::MisplacedPartial, message.to_owned())
            .emit();
    }
    is_partial
}

/// Resolve imports of `__upstream__` and of its submodules `__upstream__.sub` in the partial file
/// for module `name` to imports of the module beneath it and of the module beneath its submodule
/// `sub`. Rewriting the AST once, before anything reads it, makes the definitions phase, the
/// binder and every other reader of the import agree on the module it imports. Reports an
/// unaliased `import __upstream__.sub`, which binds `__upstream__` to the module beneath and
/// makes `sub` an attribute of it, since no import of the reserved name can bind that.
pub(crate) fn resolve_upstream_imports(
    module: &mut ModModule,
    name: ModuleName,
    errors: &ErrorCollector,
) {
    struct UpstreamImports<'a> {
        name: ModuleName,
        errors: &'a ErrorCollector,
    }

    impl UpstreamImports<'_> {
        /// The reserved name for `module`, if it is `__upstream__` or one of its submodules.
        fn resolve(&self, module: &str) -> Option<Name> {
            let rest = module.strip_prefix(UPSTREAM_MODULE)?;
            (rest.is_empty() || rest.starts_with('.'))
                .then(|| Name::new(format!("{}{rest}", ModuleName::upstream(self.name))))
        }
    }

    impl Transformer for UpstreamImports<'_> {
        fn visit_stmt(&self, stmt: &mut Stmt) {
            match stmt {
                Stmt::ImportFrom(x) if x.level == 0 => {
                    if let Some(module) = &mut x.module
                        && let Some(id) = self.resolve(&module.id)
                    {
                        module.id = id;
                    }
                }
                Stmt::Import(x) => {
                    for alias in &mut x.names {
                        let Some(id) = self.resolve(&alias.name.id) else {
                            continue;
                        };
                        if alias.asname.is_none() {
                            if alias.name.id == UPSTREAM_MODULE {
                                alias.asname =
                                    Some(Identifier::new(UPSTREAM_MODULE, alias.name.range));
                            } else {
                                self.errors
                                    .error_builder(
                                        alias.range,
                                        ErrorKind::Unsupported,
                                        format!("`import {}` needs an alias", alias.name.id),
                                    )
                                    .emit();
                            }
                        }
                        alias.name.id = id;
                    }
                }
                _ => {}
            }
            walk_stmt(self, stmt);
        }

        /// Expressions contain no import statements.
        fn visit_expr(&self, _: &mut Expr) {}
    }

    walk_body(&UpstreamImports { name, errors }, &mut module.body);
}
