/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! Shape-stub files marked `# pyrefly: partial`, which patch the module beneath them instead of
//! replacing it.

use pyrefly_config::error_kind::ErrorKind;
use pyrefly_python::ignore::is_partial_directive;
use pyrefly_python::ignore::preamble_end;
use pyrefly_python::module::Module;
use ruff_python_ast::Stmt;

use crate::error::collector::ErrorCollector;

/// Report the `# pyrefly: partial` directives in the module with statements `body` that have no
/// effect: those after the module's preamble (see `preamble_end`), and those outside a shape-stub
/// package.
pub(crate) fn check_partial_directives(
    body: &[Stmt],
    module_info: &Module,
    errors: &ErrorCollector,
) {
    let preamble_end = preamble_end(body);
    for range in module_info
        .ignore()
        .comment_ranges()
        .filter(|range| is_partial_directive(module_info.code_at(*range)))
    {
        let message = if preamble_end.is_some_and(|end| range.start() >= end) {
            "`# pyrefly: partial` must come before the first statement"
        } else if !module_info.path().is_shape_stub(module_info.name()) {
            "`# pyrefly: partial` is only supported in shape-stub packages"
        } else {
            continue;
        };
        errors
            .error_builder(range, ErrorKind::MisplacedPartial, message.to_owned())
            .emit();
    }
}
