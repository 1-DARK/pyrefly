/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! A scope's flow state.

use pyrefly_graph::index::Idx;
use ruff_python_ast::name::Name;
use starlark_map::small_map::SmallMap;

use crate::binding::binding::Key;
use crate::binding::bindings::InitializationStatus;
use crate::binding::narrow::ExcludedNonePairs;
use crate::binding::scope::GuardedInitialization;

/// The facts about a path that are not about a name.
#[derive(Debug, Clone, Default)]
pub(super) struct PathFacts {
    /// Pairs for which the path excludes both values being `None`.
    pub(super) excluded_none_pairs: ExcludedNonePairs,
    /// Attribute initialization has no type to merge and needs no Phi bindings.
    /// An absent entry means the attribute is not initialized on this path.
    pub(super) instance_attribute_initialization: SmallMap<Name, InitializationStatus>,
    /// Names that are initialized whenever a test of another name holds.
    pub(super) guarded_initializations: Vec<GuardedInitialization>,
    /// Whether control flow has terminated on this path.
    ///
    /// We continue to analyze the rest of the code after a path terminates, but we don't include
    /// terminated paths when merging after loops and branches.
    pub(super) has_terminated: bool,
    /// Whether any path that terminated this one did so by raising. Only those can be swallowed
    /// by an enclosing `with`. Meaningless unless `has_terminated`.
    pub(super) terminated_by_raise: bool,
    /// Set in a subset of the cases where `has_terminated` is set; it is more conservative so it
    /// can be used for error reporting. Static tests like `sys.version_info` don't exclude
    /// branches at runtime, since the program may execute in different environments, and
    /// `with` blocks may swallow exceptions.
    pub(super) is_definitely_unreachable: bool,
    /// A key that solves to `Never` when control cannot leave this path normally, if any:
    /// usually the last `Binding::StmtExpr`, which may be a `NoReturn` call, or a binding
    /// wrapping it, such as the `Binding::BranchEnd` of an `if` suite that its test makes dead.
    /// Used to check for type-based termination at solve time.
    pub(super) last_stmt_expr: Option<Idx<Key>>,
    /// The name of the function defined by the immediately preceding statement on this path,
    /// and whether it was decorated with `@overload`.
    pub(super) last_func_def: Option<(Name, bool)>,
}
