/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::collections::HashMap;
use std::ops::ControlFlow;

use pyrefly_graph::index::Idx;
use pyrefly_python::ast::Ast;
use pyrefly_python::short_identifier::ShortIdentifier;
use ruff_python_ast::AnyNodeRef;
use ruff_python_ast::Expr;
use ruff_python_ast::ExprName;
use ruff_python_ast::Stmt;
use ruff_python_ast::StmtFunctionDef;
use ruff_python_ast::name::Name;
use ruff_text_size::Ranged;
use ruff_text_size::TextRange;
use serde::Serialize;
use starlark_map::Hashed;
use starlark_map::small_map::SmallMap;
use starlark_map::small_set::SmallSet;

use crate::binding::binding::Key;
use crate::binding::use_def::UseDefWalk;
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

/// The variables that each function captures, in the order in which the functions and their
/// captures first appear in the module.
#[derive(Debug, Clone)]
pub(crate) struct ModuleCapturedVariables<Function: FunctionTrait>(
    SmallMap<Function, SmallMap<Name, CaptureKind<Function>>>,
);

impl<Function: FunctionTrait> ModuleCapturedVariables<Function> {
    #[cfg(test)]
    pub(crate) fn into_iter(
        self,
    ) -> impl Iterator<Item = (Function, SmallMap<Name, CaptureKind<Function>>)> {
        self.0.into_iter()
    }

    pub(crate) fn get<'a>(
        &'a self,
        function_ref: &Function,
    ) -> Option<&'a SmallMap<Name, CaptureKind<Function>>> {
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
    /// The names that each function declares `nonlocal`, which capture the variable of a function
    /// that the function is nested in.
    nonlocal_names: HashMap<FunctionRef, SmallSet<Name>>,
    /// The definitions of names that their function declares `nonlocal`, each with the function.
    /// They define the variable of the function that owns it, which
    /// `build_definition_to_function_map` finds from the binder.
    nonlocal_definitions: Vec<(Idx<Key>, FunctionRef)>,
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
            if self
                .nonlocal_names
                .get(&current_function)
                .is_some_and(|names| names.contains(name))
            {
                self.nonlocal_definitions.push((idx, current_function));
                return;
            }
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
            // A `global` or `nonlocal` declaration precedes every definition of its names in the
            // function.
            Stmt::Global(x) => {
                if let Some(current_function) = self.current_function(scopes) {
                    self.global_names
                        .entry(current_function)
                        .or_default()
                        .extend(x.names.iter().map(|name| name.id.clone()));
                }
            }
            Stmt::Nonlocal(x) => {
                if let Some(current_function) = self.current_function(scopes) {
                    self.nonlocal_names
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
        nonlocal_names: HashMap::new(),
        nonlocal_definitions: Vec::new(),
        module_context: context,
    };
    visit_module_ast(&mut visitor, context);

    // A definition under `nonlocal` defines the variable of the function that owns it, so that
    // every definition of a variable maps to one function. The binder records the variable's first
    // definition, of any kind, which is in the owner.
    let bindings = context.answers_context.bindings();
    for (definition, function) in visitor.nonlocal_definitions {
        let owner = bindings
            .scoped_name_of(bindings.idx_to_key(definition).range())
            .and_then(|scoped_name| owning_function(context, scoped_name.first))
            // A `nonlocal` declaration that captures no variable is an error, which leaves the
            // definitions under it to the function that declares it.
            .unwrap_or(function);
        assert!(
            definition_to_function_map
                .insert(definition, owner)
                .is_none(),
            "Found multiple definitions for {definition:?}",
        );
    }
    definition_to_function_map
}

/// The function whose parameters or body hold the definition at `range`.
fn owning_function(context: &ModuleContext, range: TextRange) -> Option<FunctionRef> {
    Ast::locate_node(&context.answers_context.ast, range.start())
        .into_iter()
        .find_map(|node| match node {
            AnyNodeRef::StmtFunctionDef(function_def)
                if function_def
                    .parameters
                    .iter()
                    .any(|parameter| parameter.name().range() == range)
                    || function_def
                        .body
                        .iter()
                        .any(|stmt| stmt.range().contains_range(range)) =>
            {
                Some(function_def)
            }
            _ => None,
        })
        .and_then(|function_def| {
            context
                .resolver
                .current_module_solutions()
                .module_index
                .get_function_ref_by_short_identifier(
                    ShortIdentifier::new(&function_def.name),
                    false,
                )
        })
}

struct CapturedVariableVisitor<'a> {
    // Map from a captured variable to the function that defines it, if any.
    captured_variables: &'a mut SmallMap<FunctionRef, SmallMap<Name, CaptureKind<FunctionRef>>>,
    definition_to_function_map: &'a HashMap<Idx<Key>, FunctionRef>,
    module_context: &'a ModuleContext<'a>,
    current_exported_function: Option<FunctionRef>,
    /// One use-def walk for the module, whose records of long chains every read shares.
    walk: UseDefWalk<'a>,
}

impl<'a> CapturedVariableVisitor<'a> {
    /// Records that the current function captures `name` from each function that defines one of
    /// the definitions that reach `idx` (see `UseDefWalk::walk`). The walk passes a `nonlocal` or
    /// `global` name to the definitions that it captures.
    fn check_captures(&mut self, idx: Idx<Key>, name: &Name) {
        let definition_to_function_map = self.definition_to_function_map;
        let mut definitions: Vec<&FunctionRef> = Vec::new();
        let _ = self.walk.walk(idx, |end| {
            if let Some(definition) = definition_to_function_map.get(&end)
                && !definitions.contains(&definition)
            {
                definitions.push(definition);
            }
            ControlFlow::Continue(())
        });
        debug_assert!(
            definitions
                .iter()
                .filter(|definition| Some(**definition) != self.current_exported_function.as_ref())
                .count()
                <= 1,
            "The definitions of a captured variable `{name}` map to one function"
        );
        for definition in definitions {
            self.check_capture(definition, name);
        }
    }

    fn check_capture(&mut self, definition: &FunctionRef, name: &Name) {
        if let Some(current_function) = &self.current_exported_function
            && definition != current_function
            && !matches!(definition.function_id, FunctionId::ClassTopLevel { .. })
        {
            let capture = if definition.function_id == FunctionId::ModuleTopLevel {
                CaptureKind::Global
            } else {
                CaptureKind::Local(definition.clone())
            };
            self.captured_variables
                .entry(current_function.clone())
                .or_default()
                .insert(name.clone(), capture);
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

        if let Expr::Name(x) = expr
            && let Some(target) = self
                .module_context
                .answers_context
                .bindings()
                .read_target(ShortIdentifier::expr_name(x))
        {
            self.check_captures(target, x.id());
        }
    }

    fn visit_statement(&mut self, stmt: &Stmt, _scopes: &Scopes) {
        if self.current_exported_function.is_none() {
            return;
        }

        let names = match stmt {
            Stmt::Nonlocal(nonlocal) => &nonlocal.names,
            Stmt::Global(global) => &global.names,
            _ => return,
        };
        for identifier in names {
            if let Some(idx) = self
                .module_context
                .answers_context
                .bindings()
                .key_to_idx_hashed_opt(Hashed::new(&Key::MutableCapture(ShortIdentifier::new(
                    identifier,
                ))))
            {
                self.check_captures(idx, identifier.id());
            }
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
    let mut captured_variables = SmallMap::new();
    let mut visitor = CapturedVariableVisitor {
        captured_variables: &mut captured_variables,
        definition_to_function_map: &definition_to_function_map,
        module_context: context,
        current_exported_function: None,
        walk: context.answers_context.bindings().use_def(),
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
