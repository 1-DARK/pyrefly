/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use pyrefly_python::ast::Ast;
use pyrefly_python::module_name::ModuleName;
use pyrefly_python::short_identifier::ShortIdentifier;
use pyrefly_types::types::Type;
use ruff_python_ast::Expr;
use ruff_python_ast::ExprName;
use ruff_python_ast::Stmt;
use ruff_python_ast::name::Name;
use ruff_text_size::Ranged;
use serde::Serialize;
use starlark_map::Hashed;
use starlark_map::small_map::SmallMap;

use crate::binding::binding::Key;
use crate::report::pysa::context::ModuleAnswersContext;
use crate::report::pysa::context::ModuleContext;
use crate::report::pysa::location::PysaLocation;
use crate::report::pysa::module::ModuleId;
use crate::report::pysa::types::PysaType;
use crate::report::pysa::types::is_bound_method_like;
use crate::report::pysa::types::preprocess_type;

/// Represents information about a global variable, collected in a pre-analysis step.
/// See `GlobalVariable` for the type exported to Pysa. This only store memory-efficient information.
#[derive(Debug, Clone)]
pub(crate) struct GlobalVariableBase {
    pub(crate) type_: Option<Type>,
    pub(crate) name: Name,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub(crate) struct GlobalVariable {
    #[serde(rename = "type", skip_serializing_if = "Option::is_none")]
    pub(crate) type_: Option<PysaType>,
    pub(crate) location: PysaLocation,
}

/// A reference to a global variable.
#[derive(Debug, Clone, Serialize, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct GlobalVariableRef {
    pub(crate) module_id: ModuleId,
    pub(crate) module_name: ModuleName, // For debugging purposes only. Reader should use the module id.
    pub(crate) name: Name,
}

#[derive(Debug, Clone)]
pub(crate) struct ModuleGlobalVariables(SmallMap<ShortIdentifier, GlobalVariableBase>);

impl ModuleGlobalVariables {
    pub(crate) fn new() -> Self {
        Self(SmallMap::new())
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(crate) fn get(&self, short_identifier: ShortIdentifier) -> Option<&GlobalVariableBase> {
        self.0.get(&short_identifier)
    }

    pub(crate) fn contains(&self, name: &Name) -> bool {
        self.0.values().any(|global| global.name == *name)
    }
}

impl GlobalVariable {
    fn from_base(
        identifier: ShortIdentifier,
        base: &GlobalVariableBase,
        context: &ModuleContext,
    ) -> Self {
        Self {
            type_: base
                .type_
                .as_ref()
                .map(|type_| PysaType::from_type(type_, context)),
            location: PysaLocation::from_text_range(
                identifier.range(),
                &context.answers_context.module_info,
            ),
        }
    }
}

fn visit_assign_target(
    target: &Expr,
    global_variables: &mut ModuleGlobalVariables,
    context: &ModuleAnswersContext,
) {
    Ast::expr_lvalue(target, &mut |global: &ExprName| {
        let short_identifier = ShortIdentifier::expr_name(global);
        let type_ = context
            .bindings()
            .key_to_idx_hashed_opt(Hashed::new(&Key::Definition(short_identifier)))
            .and_then(|idx| context.answers.get_idx(idx));
        if let Some(type_) = type_
            && (type_.ty().is_raw_legacy_type_variable() || is_bound_method_like(type_.ty()))
        {
            // Don't export:
            // - Type variable, such as `T = TypeVar("T")`
            // - Aliases to bound method, such as `inst = Random(); random = inst.random`
            return;
        }
        global_variables
            .0
            .entry(short_identifier)
            .or_insert(GlobalVariableBase {
                type_: type_.map(|type_| preprocess_type(type_.ty(), context)),
                name: global.id.clone(),
            });
    });
}

fn visit_statement(
    stmt: &Stmt,
    global_variables: &mut ModuleGlobalVariables,
    context: &ModuleAnswersContext,
) {
    match stmt {
        Stmt::Assign(assign) => {
            for t in &assign.targets {
                visit_assign_target(t, global_variables, context);
            }
        }
        Stmt::AnnAssign(assign) => {
            visit_assign_target(&assign.target, global_variables, context);
        }
        Stmt::AugAssign(assign) => {
            visit_assign_target(&assign.target, global_variables, context);
        }
        Stmt::For(for_stmt) => {
            visit_statements(for_stmt.body.iter(), global_variables, context);
            visit_statements(for_stmt.orelse.iter(), global_variables, context);
        }
        Stmt::While(while_stmt) => {
            visit_statements(while_stmt.body.iter(), global_variables, context);
            visit_statements(while_stmt.orelse.iter(), global_variables, context);
        }
        Stmt::If(if_stmt) => {
            visit_statements(if_stmt.body.iter(), global_variables, context);
            for elif_else_clause in &if_stmt.elif_else_clauses {
                visit_statements(elif_else_clause.body.iter(), global_variables, context);
            }
        }
        Stmt::With(with_stmt) => {
            visit_statements(with_stmt.body.iter(), global_variables, context);
        }
        Stmt::Match(match_stmt) => {
            for case in &match_stmt.cases {
                visit_statements(case.body.iter(), global_variables, context);
            }
        }
        Stmt::Try(try_stmt) => {
            visit_statements(try_stmt.body.iter(), global_variables, context);
            visit_statements(try_stmt.orelse.iter(), global_variables, context);
            visit_statements(try_stmt.finalbody.iter(), global_variables, context);
            for ruff_python_ast::ExceptHandler::ExceptHandler(except_handler) in &try_stmt.handlers
            {
                visit_statements(except_handler.body.iter(), global_variables, context);
            }
        }
        Stmt::FunctionDef(_)
        | Stmt::ClassDef(_)
        | Stmt::Expr(_)
        | Stmt::Return(_)
        | Stmt::Delete(_)
        | Stmt::Raise(_)
        | Stmt::Assert(_)
        | Stmt::TypeAlias(_)
        | Stmt::Import(_)
        | Stmt::ImportFrom(_)
        | Stmt::Global(_)
        | Stmt::Nonlocal(_)
        | Stmt::Pass(_)
        | Stmt::Break(_)
        | Stmt::Continue(_)
        | Stmt::IpyEscapeCommand(_) => {
            // do nothing.
        }
    }
}

fn visit_statements<'a>(
    statements: impl Iterator<Item = &'a Stmt>,
    global_variables: &mut ModuleGlobalVariables,
    context: &ModuleAnswersContext,
) {
    for stmt in statements {
        visit_statement(stmt, global_variables, context);
    }
}

/// Collect global variables for a single module.
pub(crate) fn collect_global_variables_for_module(
    context: &ModuleAnswersContext,
) -> ModuleGlobalVariables {
    let mut global_variables = ModuleGlobalVariables::new();
    visit_statements(context.ast.body.iter(), &mut global_variables, context);
    global_variables
}

pub(crate) fn export_global_variables(
    module_global_variables: &ModuleGlobalVariables,
    context: &ModuleContext,
) -> SmallMap<Name, GlobalVariable> {
    let mut global_variables: SmallMap<Name, GlobalVariable> = SmallMap::new();
    for (short_identifier, global) in &module_global_variables.0 {
        let new_global = GlobalVariable::from_base(*short_identifier, global, context);
        match global_variables.get_mut(&global.name) {
            // Preserve the entry with the lowest location.
            Some(existing_global) => {
                if new_global.location < existing_global.location {
                    *existing_global = new_global;
                }
            }
            None => {
                global_variables.insert(global.name.clone(), new_global);
            }
        }
    }
    global_variables
}
