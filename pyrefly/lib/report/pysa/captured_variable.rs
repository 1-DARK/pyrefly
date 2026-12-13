/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::collections::HashMap;

use pyrefly_graph::index::Idx;
use pyrefly_python::ast::Ast;
use pyrefly_python::short_identifier::ShortIdentifier;
use ruff_python_ast::Expr;
use ruff_python_ast::ExprName;
use ruff_python_ast::Stmt;
use ruff_python_ast::StmtFunctionDef;
use ruff_python_ast::name::Name;
use serde::Serialize;
use starlark_map::Hashed;
use starlark_map::small_set::SmallSet;

use crate::binding::binding::Binding;
use crate::binding::binding::Key;
use crate::binding::binding::ReadKind;
use crate::report::pysa::ast_visitor::AstScopedVisitor;
use crate::report::pysa::ast_visitor::ExportClassDecorators;
use crate::report::pysa::ast_visitor::ExportDefaultArguments;
use crate::report::pysa::ast_visitor::ExportFunctionDecorators;
use crate::report::pysa::ast_visitor::ScopeExportedFunctionFlags;
use crate::report::pysa::ast_visitor::Scopes;
use crate::report::pysa::ast_visitor::visit_module_ast;
use crate::report::pysa::call_graph::FunctionTrait;
use crate::report::pysa::context::ModuleContext;
use crate::report::pysa::function::FunctionId;
use crate::report::pysa::function::FunctionRef;

#[derive(Debug, Clone, Serialize, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct CapturedVariableRef<Function: FunctionTrait> {
    pub(crate) outer_function: Function,
    pub(crate) name: Name,
}

impl<Function: FunctionTrait> CapturedVariableRef<Function> {
    #[cfg(test)]
    pub(crate) fn map_function<OutputFunction: FunctionTrait, MapFunction>(
        self,
        map: &MapFunction,
    ) -> CapturedVariableRef<OutputFunction>
    where
        MapFunction: Fn(Function) -> OutputFunction,
    {
        CapturedVariableRef {
            outer_function: map(self.outer_function),
            name: self.name,
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) enum CaptureKind<Function: FunctionTrait> {
    Local(Function),
    Global,
}

#[derive(Debug, Clone)]
pub(crate) struct ModuleCapturedVariables<Function: FunctionTrait>(
    HashMap<Function, HashMap<Name, CaptureKind<Function>>>,
);

impl<Function: FunctionTrait> ModuleCapturedVariables<Function> {
    #[cfg(test)]
    pub(crate) fn into_iter(
        self,
    ) -> impl Iterator<Item = (Function, HashMap<Name, CaptureKind<Function>>)> {
        self.0.into_iter()
    }

    pub(crate) fn get<'a>(
        &'a self,
        function_ref: &Function,
    ) -> Option<&'a HashMap<Name, CaptureKind<Function>>> {
        self.0.get(function_ref)
    }
}

static SCOPE_EXPORTED_FUNCTION_FLAGS: ScopeExportedFunctionFlags = ScopeExportedFunctionFlags {
    include_top_level: true,
    include_class_top_level: true,
    include_function_decorators: ExportFunctionDecorators::InParentScope,
    include_class_decorators: ExportClassDecorators::InParentScope,
    include_default_arguments: ExportDefaultArguments::InParentScope,
};

struct DefinitionToFunctionMapVisitor<'a> {
    definition_to_function_map: &'a mut HashMap<Idx<Key>, FunctionRef>,
    /// The names that each function declares `global`, whose definitions in it define the
    /// module's globals.
    global_names: HashMap<FunctionRef, SmallSet<Name>>,
    module_context: &'a ModuleContext<'a>,
}

impl<'a> DefinitionToFunctionMapVisitor<'a> {
    fn current_function(&self, scopes: &Scopes) -> Option<FunctionRef> {
        scopes.current_exported_function(
            self.module_context.answers_context.module_id,
            self.module_context.answers_context.module_info.name(),
            &SCOPE_EXPORTED_FUNCTION_FLAGS,
        )
    }

    fn bind_name(&mut self, name: &Name, key: Key, scopes: &Scopes) {
        if let Some(idx) = self
            .module_context
            .answers_context
            .bindings()
            .key_to_idx_hashed_opt(Hashed::new(&key))
            && let Some(current_function) = self.current_function(scopes)
        {
            let defining_function = if self
                .global_names
                .get(&current_function)
                .is_some_and(|names| names.contains(name))
            {
                FunctionRef {
                    function_id: FunctionId::ModuleTopLevel,
                    function_name: Name::from("$toplevel"),
                    ..current_function
                }
            } else {
                current_function
            };
            assert!(
                self.definition_to_function_map
                    .insert(idx, defining_function)
                    .is_none(),
                "Found multiple definitions for {:?}",
                key,
            );
        }
    }

    fn bind_assign_target(&mut self, target: &Expr, scopes: &Scopes) {
        Ast::expr_lvalue(target, &mut |name: &ExprName| {
            self.bind_name(
                &name.id,
                Key::Definition(ShortIdentifier::expr_name(name)),
                scopes,
            );
        });
    }
}

impl<'a> AstScopedVisitor for DefinitionToFunctionMapVisitor<'a> {
    fn visit_statement(&mut self, stmt: &Stmt, scopes: &Scopes) {
        match stmt {
            Stmt::Assign(x) => {
                for target in &x.targets {
                    self.bind_assign_target(target, scopes);
                }
            }
            Stmt::AnnAssign(x) => self.bind_assign_target(&x.target, scopes),
            Stmt::AugAssign(x) => self.bind_assign_target(&x.target, scopes),
            // A `global` declaration precedes every definition of its names in the function.
            Stmt::Global(x) => {
                if let Some(current_function) = self.current_function(scopes) {
                    self.global_names
                        .entry(current_function)
                        .or_default()
                        .extend(x.names.iter().map(|name| name.id.clone()));
                }
            }
            _ => (),
        }
    }

    fn enter_function_scope(&mut self, function_def: &StmtFunctionDef, scopes: &Scopes) {
        for p in function_def.parameters.iter_non_variadic_params() {
            self.bind_name(
                &p.parameter.name.id,
                Key::Definition(ShortIdentifier::new(&p.parameter.name)),
                scopes,
            );
        }
        if let Some(args) = &function_def.parameters.vararg {
            self.bind_name(
                &args.name.id,
                Key::Definition(ShortIdentifier::new(&args.name)),
                scopes,
            );
        }
        if let Some(kwargs) = &function_def.parameters.kwarg {
            self.bind_name(
                &kwargs.name.id,
                Key::Definition(ShortIdentifier::new(&kwargs.name)),
                scopes,
            );
        }
    }

    fn visit_type_annotations() -> bool {
        false
    }
}

fn build_definition_to_function_map(context: &ModuleContext) -> HashMap<Idx<Key>, FunctionRef> {
    let mut definition_to_function_map = HashMap::new();
    let mut visitor = DefinitionToFunctionMapVisitor {
        definition_to_function_map: &mut definition_to_function_map,
        global_names: HashMap::new(),
        module_context: context,
    };
    visit_module_ast(&mut visitor, context);
    definition_to_function_map
}

struct CapturedVariableVisitor<'a> {
    // Map from a captured variable to the function that defines it, if any.
    captured_variables: &'a mut HashMap<FunctionRef, HashMap<Name, CaptureKind<FunctionRef>>>,
    definition_to_function_map: &'a HashMap<Idx<Key>, FunctionRef>,
    module_context: &'a ModuleContext<'a>,
    current_exported_function: Option<FunctionRef>,
}

impl<'a> CapturedVariableVisitor<'a> {
    fn check_capture(&mut self, definition: Option<FunctionRef>, name: &Name) {
        if let Some(definition) = definition
            && let Some(current_function) = &self.current_exported_function
            && definition != *current_function
            && !matches!(definition.function_id, FunctionId::ClassTopLevel { .. })
        {
            let capture = if definition.function_id == FunctionId::ModuleTopLevel {
                CaptureKind::Global
            } else {
                CaptureKind::Local(definition)
            };
            self.captured_variables
                .entry(current_function.clone())
                .or_default()
                .insert(name.clone(), capture);
        }
    }

    /// The function defining what the read of a name at `read` reads.
    fn get_definition_from_read(&self, read: ShortIdentifier) -> Option<FunctionRef> {
        let entry = self.module_context.answers_context.bindings().read(read)?;
        match entry.kind {
            ReadKind::Plain => self.get_definition_from_idx(
                entry.target,
                /* seen */ SmallSet::new(),
                /* depth */ 0,
            ),
            ReadKind::Promoted | ReadKind::FirstUse | ReadKind::Computed => {
                self.get_definition_from_forward(entry.target)
            }
        }
    }

    /// The function defining what the key `key` forwards to.
    fn get_definition_from_usage(&self, key: Key) -> Option<FunctionRef> {
        let idx = self
            .module_context
            .answers_context
            .bindings()
            .key_to_idx_hashed_opt(Hashed::new(&key))?;
        self.get_definition_from_forward(idx)
    }

    fn get_definition_from_forward(&self, idx: Idx<Key>) -> Option<FunctionRef> {
        let binding = self.module_context.answers_context.bindings().get(idx);
        match binding {
            Binding::Forward(definition_idx)
            | Binding::PromoteForward(definition_idx)
            | Binding::ForwardToFirstUse(definition_idx) => {
                self.get_definition_from_idx(
                    *definition_idx,
                    /* seen */ SmallSet::new(),
                    /* depth */ 0,
                )
            }
            _ => None,
        }
    }

    fn get_definition_from_idx(
        &self,
        idx: Idx<Key>,
        mut seen: SmallSet<Idx<Key>>,
        mut depth: u32,
    ) -> Option<FunctionRef> {
        if let Some(function_ref) = self.definition_to_function_map.get(&idx) {
            return Some(function_ref.clone());
        }

        // Avoid cycles in bindings.
        if seen.contains(&idx) {
            return None;
        }
        seen.insert(idx);

        // Avoid a bottleneck with very deep AST nodes.
        if depth >= 10 {
            return None;
        }
        depth += 1;

        let binding = self.module_context.answers_context.bindings().get(idx);
        match binding {
            Binding::Forward(idx)
            | Binding::PromoteForward(idx)
            | Binding::ForwardToFirstUse(idx)
            | Binding::Narrow(idx, _, _) => self.get_definition_from_idx(*idx, seen, depth),
            Binding::Phi(_, branches, _) => {
                for branch in branches {
                    if let Some(function_ref) =
                        self.get_definition_from_idx(branch.value_key, seen.clone(), depth)
                    {
                        return Some(function_ref);
                    }
                }
                None
            }
            _ => None,
        }
    }
}

impl<'a> AstScopedVisitor for CapturedVariableVisitor<'a> {
    fn on_scope_update(&mut self, scopes: &Scopes) {
        self.current_exported_function = scopes.current_exported_function(
            self.module_context.answers_context.module_id,
            self.module_context.answers_context.module_info.name(),
            &SCOPE_EXPORTED_FUNCTION_FLAGS,
        );
    }

    fn visit_expression(
        &mut self,
        expr: &Expr,
        _scopes: &Scopes,
        _parent_expression: Option<&Expr>,
        _current_statement: Option<&Stmt>,
    ) {
        if self.current_exported_function.is_none() {
            return;
        }

        match expr {
            Expr::Name(x) => {
                self.check_capture(
                    self.get_definition_from_read(ShortIdentifier::expr_name(x)),
                    x.id(),
                );
            }
            _ => (),
        }
    }

    fn visit_statement(&mut self, stmt: &Stmt, _scopes: &Scopes) {
        if self.current_exported_function.is_none() {
            return;
        }

        match stmt {
            Stmt::Nonlocal(nonlocal) => {
                for identifier in &nonlocal.names {
                    self.check_capture(
                        self.get_definition_from_usage(Key::MutableCapture(ShortIdentifier::new(
                            identifier,
                        ))),
                        identifier.id(),
                    );
                }
            }
            Stmt::Global(global) => {
                for identifier in &global.names {
                    self.check_capture(
                        self.get_definition_from_usage(Key::MutableCapture(ShortIdentifier::new(
                            identifier,
                        ))),
                        identifier.id(),
                    );
                }
            }
            _ => (),
        }
    }

    fn visit_type_annotations() -> bool {
        false
    }
}

pub(crate) fn collect_captured_variables_for_module(
    context: &ModuleContext,
) -> ModuleCapturedVariables<FunctionRef> {
    let definition_to_function_map = build_definition_to_function_map(context);
    let mut captured_variables = HashMap::new();
    let mut visitor = CapturedVariableVisitor {
        captured_variables: &mut captured_variables,
        definition_to_function_map: &definition_to_function_map,
        module_context: context,
        current_exported_function: None,
    };
    visit_module_ast(&mut visitor, context);
    ModuleCapturedVariables(captured_variables)
}

pub(crate) fn export_captured_variables_for_module(
    captured_variables: &ModuleCapturedVariables<FunctionRef>,
) -> HashMap<FunctionRef, Vec<CapturedVariableRef<FunctionRef>>> {
    captured_variables
        .clone()
        .0
        .into_iter()
        .map(|(function, captures)| {
            (
                function,
                captures
                    .into_iter()
                    .filter_map(|(name, variable_definition)| match variable_definition {
                        CaptureKind::Local(outer_function) => Some(CapturedVariableRef {
                            outer_function,
                            name,
                        }),
                        CaptureKind::Global => None,
                    })
                    .collect::<Vec<_>>(),
            )
        })
        .collect()
}
