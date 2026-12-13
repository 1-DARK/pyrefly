/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::fmt;
use std::fmt::Display;
use std::mem;
use std::slice;
use std::sync::Arc;

use itertools::Itertools;
use pyrefly_derive::TypeEq;
use pyrefly_derive::Visit;
use pyrefly_derive::VisitMut;
use pyrefly_util::assert_bytes;
use pyrefly_util::display::DisplayWith;
use pyrefly_util::display::Fmt;
use pyrefly_util::visit::Visit;
use pyrefly_util::visit::VisitMut;
use ruff_python_ast::name::Name;
use starlark_map::small_map::SmallMap;
use starlark_map::smallmap;
use vec1::Vec1;

use crate::display::TypeDisplayContext;
use crate::env::TypeEnv;
use crate::equality::TypeEq;
use crate::equality::TypeEqCtx;
use crate::facet::FacetKind;
use crate::quantified::TypeVarLike;
use crate::type_var::RestrictionKind;
use crate::type_var::TypeVar;
use crate::types::AnyStyle;
use crate::types::Type;

assert_bytes!(TypeInfo, 40);

/// The style of a phi.
///
/// When present, the base may be used to simplify the result and to
/// eliminate narrows that we don't want included (e.g. any narrow of `Any`
/// should be dropped in flow merging).
#[derive(Clone, Debug)]
pub enum JoinStyle<T> {
    // A simple merge (including Anywhere lookup), there's no base flow to compare against.
    SimpleMerge,
    // A merge where the name was already defined in the base flow, but was reassigned.
    ReassignmentOf(T),
    // A merge where the name was already defined in the base flow, and was only narrowed.
    NarrowOf(T),
}

impl<T> JoinStyle<T> {
    fn as_ref(&self) -> JoinStyle<&T> {
        match self {
            JoinStyle::SimpleMerge => JoinStyle::SimpleMerge,
            JoinStyle::ReassignmentOf(x) => JoinStyle::ReassignmentOf(x),
            JoinStyle::NarrowOf(x) => JoinStyle::NarrowOf(x),
        }
    }

    pub fn map<S>(&self, f: impl FnOnce(&T) -> S) -> JoinStyle<S> {
        match self {
            JoinStyle::SimpleMerge => JoinStyle::SimpleMerge,
            JoinStyle::ReassignmentOf(x) => JoinStyle::ReassignmentOf(f(x)),
            JoinStyle::NarrowOf(x) => JoinStyle::NarrowOf(f(x)),
        }
    }
}

/// The flow before a join that has one: its type info, and how to get the type that a facet has in
/// a type info that does not narrow the facet.
pub struct JoinBase<'a> {
    pub info: &'a TypeInfo,
    pub facet_ty: &'a dyn Fn(&TypeInfo, &Vec1<FacetKind>) -> Type,
}

impl JoinBase<'_> {
    /// The type of the facet at the end of `facets` in the base, which does not narrow it.
    fn unnarrowed(&self, facets: &Vec1<FacetKind>) -> Type {
        (self.facet_ty)(self.info, facets)
    }
}

/// The base of the join of the facets at one level of a facet tree: the base's narrows of them, if
/// any, and the base itself.
struct FacetsBase<'a> {
    narrowed: Option<NarrowedFacets>,
    flow: &'a JoinBase<'a>,
}

/// The base of the join of one facet: the base's narrow of it, if any, and the base itself.
struct FacetBase<'a> {
    narrowed: Option<NarrowedFacet>,
    flow: &'a JoinBase<'a>,
}

/// The facets of a join's base that its branches wrote (assigned or deleted) since the base. In a
/// join of narrows of the base (`JoinStyle::NarrowOf`), a written facet joins with the facets
/// below it as a reassignment of the base's facet, the way a reassigned name joins, and the other
/// facets join as narrows of the base's.
#[derive(Debug, Clone, Default)]
pub struct WrittenFacets {
    /// Whether every facet at this level was written.
    all: bool,
    /// Whether every index and key at this level was written, through a subscript whose index is
    /// not known.
    items: bool,
    facets: SmallMap<FacetKind, WrittenFacet>,
}

#[derive(Debug, Clone)]
enum WrittenFacet {
    /// The facet itself was written.
    Whole,
    /// Only facets below the facet were written.
    Below(WrittenFacets),
}

impl WrittenFacets {
    /// Record a write of the facet at the end of the chain `facets`.
    pub fn add(&mut self, facets: &Vec1<FacetKind>) {
        if let Some(written) = self.below_mut(&facets[..facets.len() - 1]) {
            written
                .facets
                .insert(facets.last().clone(), WrittenFacet::Whole);
        }
    }

    /// Record a write of every index and key of the facet at the end of the chain `prefix`, or of
    /// the base itself if `prefix` is empty.
    pub fn add_items(&mut self, prefix: &[FacetKind]) {
        if let Some(written) = self.below_mut(prefix) {
            written.items = true;
        }
    }

    /// Record a write of every facet of the base.
    pub fn add_all(&mut self) {
        self.all = true;
    }

    /// The writes below the facet at the end of the chain `prefix`, or `None` if a write of a facet
    /// on the chain covers them.
    fn below_mut(&mut self, prefix: &[FacetKind]) -> Option<&mut Self> {
        prefix.iter().try_fold(self, |written, facet| {
            match written
                .facets
                .entry(facet.clone())
                .or_insert_with(|| WrittenFacet::Below(Self::default()))
            {
                WrittenFacet::Whole => None,
                WrittenFacet::Below(below) => Some(below),
            }
        })
    }

    /// The style of the join of `facet`, given `style`, the style that the facets at this level
    /// join with, and the writes below `facet`.
    fn at<T>(&self, facet: &FacetKind, style: JoinStyle<T>) -> (JoinStyle<T>, Option<&Self>) {
        match (
            self.facets.get(facet),
            self.all || (self.items && facet.invalidate_on_unknown_assignment()),
        ) {
            (Some(WrittenFacet::Whole), _) | (_, true) => {
                let style = match style {
                    JoinStyle::NarrowOf(base) => JoinStyle::ReassignmentOf(base),
                    style => style,
                };
                (style, None)
            }
            (Some(WrittenFacet::Below(below)), false) => (style, Some(below)),
            (None, false) => (style, None),
        }
    }

    /// Whether the branches wrote `facet` or a facet below it.
    fn writes(&self, facet: &FacetKind) -> bool {
        self.all
            || (self.items && facet.invalidate_on_unknown_assignment())
            || self.facets.contains_key(facet)
    }
}

/// The `TypeInfo` datatype represents type information associated with a
/// name or expression in a control flow context.
///
/// This is distinct from `Type` because expressions and bound names can
/// track, in addition to the type of the top-level value, zero or more
/// facet narrows where we have access to additional control-flow-dependent
/// knowledge about how a chain of facet accesses will resolve.
///
/// For example:
///
/// ```python
/// x: Foo
/// if x.foo is not None x.foo.bar is None and x.baz is None:
///     # here, `x` is still `Foo` but we also can narrow
///     # `x.foo`, `x.foo.bar`, and `x.baz`.
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Visit, VisitMut, TypeEq)]
pub struct TypeInfo {
    ty: Type,
    facets: Option<Box<NarrowedFacets>>,
}

impl TypeInfo {
    pub fn of_ty(ty: Type) -> Self {
        Self { ty, facets: None }
    }

    pub fn with_ty(self, ty: Type) -> Self {
        Self {
            ty,
            facets: self.facets,
        }
    }

    pub fn map_ty(self, f: impl FnOnce(Type) -> Type) -> Self {
        Self {
            ty: f(self.ty),
            facets: self.facets,
        }
    }

    pub fn record_key_completion(&mut self, facets: &Vec1<FacetKind>, ty: Option<Type>) {
        if let Some((facet, rest)) = facets.as_slice().split_first() {
            let narrowed = self
                .facets
                .get_or_insert_with(|| Box::new(NarrowedFacets::default()));
            narrowed.ensure_completion_path(facet, rest, ty);
        }
    }

    /// Record that the facet chain `facets` is known to be present, without a narrowed value.
    pub fn record_present(&mut self, facets: &Vec1<FacetKind>) {
        self.facets
            .get_or_insert_with(|| Box::new(NarrowedFacets::default()))
            .record_present(facets);
    }

    pub fn type_at_facet(&self, facet: &FacetKind) -> Option<&Type> {
        match self.get_at_facet(facet) {
            None | Some(NarrowedFacet::WithoutRoot { .. }) => None,
            Some(NarrowedFacet::Leaf(ty)) | Some(NarrowedFacet::WithRoot(ty, _)) => Some(ty),
        }
    }

    /// Whether `facet` has a presence marker but no narrowed value of its own.
    ///
    /// Value narrows also imply presence, but callers should use the stored value directly instead
    /// of recomputing with presence-specific rules.
    pub fn has_value_less_presence(&self, facet: &FacetKind) -> bool {
        matches!(
            self.get_at_facet(facet),
            Some(NarrowedFacet::WithoutRoot { present: true, .. })
        )
    }

    pub fn at_facet(&self, facet: &FacetKind, fallback: impl Fn() -> Type) -> Self {
        match self.get_at_facet(facet) {
            None => TypeInfo::of_ty(fallback()),
            Some(NarrowedFacet::Leaf(ty)) => Self::of_ty(ty.clone()),
            Some(NarrowedFacet::WithoutRoot { facets, .. }) => Self {
                ty: fallback(),
                facets: Some(Box::new(facets.clone())),
            },
            Some(NarrowedFacet::WithRoot(ty, narrowed_facets)) => Self {
                ty: ty.clone(),
                facets: Some(Box::new(narrowed_facets.clone())),
            },
        }
    }

    pub fn with_narrow(&self, facets: &Vec1<FacetKind>, ty: Type) -> Self {
        let mut type_info = self.clone();
        type_info.add_narrow(facets, ty);
        type_info
    }

    /// Join zero or more `TypeInfo`s together:
    /// - We'll take the union of the top-level types
    /// - At facet chains where all branches narrow, take a union of the narrowed types.
    /// - Drop narrowing for facet chains where at least one branch does not narrow
    ///
    /// A branch whose type is `Never` holds on no execution, so it takes no part in the join: it
    /// would otherwise drop the facets that the other branches narrow. With no other branches, we
    /// get `Never` with no narrows.
    ///
    /// `written` holds the facets of the base that the branches wrote since it, if any.
    pub fn join(
        mut branches: Vec<Self>,
        union_types: &impl Fn(Vec<Type>) -> Type,
        is_subset_eq: &impl Fn(&Type, &Type) -> bool,
        env: &dyn TypeEnv,
        join_style: JoinStyle<JoinBase<'_>>,
        written: Option<&WrittenFacets>,
    ) -> Self {
        branches.retain(|branch| !branch.ty.is_never());
        match branches.len() {
            0 => Self::of_ty(Type::never()),
            1 => branches.pop().unwrap(),
            n => {
                let (tys, facets_branches): (Vec<Type>, Vec<Option<NarrowedFacets>>) = branches
                    .into_iter()
                    .map(|TypeInfo { ty, facets }| (ty, facets.map(|x| *x)))
                    .unzip();
                // A join of narrows keeps an unchanged error-derived `Any` rather than adding
                // concrete alternatives to it. The joins of facets do not use this rule.
                let ty = match &join_style {
                    JoinStyle::NarrowOf(base)
                        if matches!(base.info.ty, Type::Any(style) if style.is_error())
                            && tys.iter().any(|ty| ty == &base.info.ty) =>
                    {
                        base.info.ty.clone()
                    }
                    _ => join_types(
                        tys,
                        union_types,
                        is_subset_eq,
                        env,
                        join_style.map(|base| base.info.ty.clone()),
                    ),
                };
                // In a join of narrows whose writes are known, a branch without facets lacks only
                // facets that the base can stand in for (see `NarrowedFacets::join`).
                let branches = if matches!(join_style, JoinStyle::NarrowOf(_)) && written.is_some()
                {
                    facets_branches
                        .into_iter()
                        .map(Option::unwrap_or_default)
                        .collect::<Vec<_>>()
                } else {
                    facets_branches.into_iter().flatten().collect::<Vec<_>>()
                };
                let facets = if branches.len() == n {
                    NarrowedFacets::join(
                        branches,
                        union_types,
                        is_subset_eq,
                        env,
                        join_style.as_ref().map(|base| FacetsBase {
                            narrowed: base.info.facets.as_ref().map(|f| f.as_ref().clone()),
                            flow: base,
                        }),
                        written,
                        &[],
                    )
                } else {
                    // at least one branch had empty facets, we should drop facets from the join
                    None
                };
                Self {
                    ty,
                    facets: facets.map(Box::new),
                }
            }
        }
    }

    /// Add a narrow to the TypeInfo. This is used for narrowing conditions, not assignment - it
    /// only adds a new narrow (possibly overwriting any preexisting narrow), without changing subtrees.
    fn add_narrow(&mut self, facets: &Vec1<FacetKind>, ty: Type) {
        if let Some((facet, more_facets)) = facets.split_first() {
            if let Some(narrowed_facets) = &mut self.facets {
                narrowed_facets.add_narrow(facet, more_facets, ty);
            } else {
                self.facets = Some(Box::new(NarrowedFacets::of_narrow(
                    facet.clone(),
                    more_facets,
                    ty,
                )));
            }
        } else {
            unreachable!(
                "We know the Vec1 will split. But the safe API, split_off_first, is not ref-based."
            )
        }
    }

    /// Update for an assignment. This is different from `add_narrow` for two reasons:
    /// - It invalidates any existing subtree at that facet chain in addition to narrowing.
    /// - There may not be a type available for the assignment (in which case we *just* invalidate)
    pub fn update_for_assignment(&mut self, facets: &Vec1<FacetKind>, ty: Option<Type>) {
        if let Some((facet, more_facets)) = facets.split_first() {
            if let Some(narrowed_facets) = &mut self.facets {
                // If there might be an existing narrow, we need to recurse down the chain of facets and update.
                narrowed_facets.update_for_assignment(facet, more_facets, ty);
            } else if let Some(ty) = ty {
                // If there is no existing narrow and a Type is available, we should create a narrow.
                self.facets = Some(Box::new(NarrowedFacets::of_narrow(
                    facet.clone(),
                    more_facets,
                    ty,
                )));
            } // ... else we have no type nor an existing narrow, nothing to do
        } else {
            unreachable!(
                "We know the Vec1 will split. But the safe API, split_off_first, is not ref-based."
            )
        }
    }

    /// When we assign to a facet chain containing an unknown index, we don't know which index changed
    /// and have to invalidate all of them.
    pub fn invalidate_all_indexes_for_assignment(&mut self, facets: &[FacetKind]) {
        if let Some(narrowed_facets) = &mut self.facets {
            narrowed_facets.clear_index_narrows(facets);
        }
    }

    /// Return the known narrowings for dictionary-style key facets at the provided prefix.
    ///
    /// The `prefix` is the sequence of facets (attributes, indexes, and keys) that identify the
    /// container whose keys we are interested in. When the prefix is empty, this inspects the
    /// top-level facets on the `TypeInfo` itself.
    pub fn key_facets_at(&self, prefix: &[FacetKind]) -> Vec<(String, Option<Type>)> {
        fn collect_keys(facets: &NarrowedFacets) -> Vec<(String, Option<Type>)> {
            facets
                .0
                .iter()
                .filter_map(|(facet, narrowed)| {
                    if let FacetKind::Key(key) = facet {
                        let ty = match narrowed {
                            NarrowedFacet::Leaf(ty) => Some(ty.clone()),
                            NarrowedFacet::WithRoot(ty, _) => Some(ty.clone()),
                            NarrowedFacet::WithoutRoot { completion_ty, .. } => {
                                completion_ty.clone()
                            }
                        };
                        Some((key.clone(), ty))
                    } else {
                        None
                    }
                })
                .collect()
        }

        fn descend<'a>(
            mut current: &'a NarrowedFacets,
            prefix: &[FacetKind],
        ) -> Option<&'a NarrowedFacets> {
            for facet in prefix {
                let narrowed = current.0.get(facet)?;
                match narrowed {
                    NarrowedFacet::Leaf(_) => return None,
                    NarrowedFacet::WithRoot(_, nested) => {
                        current = nested;
                    }
                    NarrowedFacet::WithoutRoot { facets, .. } => {
                        current = facets;
                    }
                }
            }
            Some(current)
        }

        match &self.facets {
            Some(facets) => {
                if prefix.is_empty() {
                    collect_keys(facets.as_ref())
                } else if let Some(target) = descend(facets.as_ref(), prefix) {
                    collect_keys(target)
                } else {
                    Vec::new()
                }
            }
            None => Vec::new(),
        }
    }

    /// Returns true if this TypeInfo has any facet narrows.
    pub fn has_facets(&self) -> bool {
        self.facets.is_some()
    }

    pub fn ty(&self) -> &Type {
        &self.ty
    }

    pub fn into_ty(self) -> Type {
        self.ty
    }

    pub fn arc_clone(self: Arc<Self>) -> Self {
        Arc::unwrap_or_clone(self)
    }

    fn get_at_facet(&self, facet: &FacetKind) -> Option<&NarrowedFacet> {
        if let Some(narrowed_facets) = &self.facets {
            narrowed_facets.get(facet)
        } else {
            None
        }
    }

    /// Top-level attribute facets that store a narrowed value.
    pub fn narrowed_attribute_types(&self) -> Vec<(&Name, &Type)> {
        let Some(facets) = &self.facets else {
            return Vec::new();
        };
        facets
            .0
            .iter()
            .filter_map(|(kind, _)| match kind {
                FacetKind::Attribute(name) => self.type_at_facet(kind).map(|ty| (name, ty)),
                _ => None,
            })
            .collect()
    }

    /// `ctx` must have been created from every type in this `TypeInfo`.
    pub fn display_with_context<'a>(
        &'a self,
        ctx: &'a TypeDisplayContext<'a>,
    ) -> impl Display + 'a {
        Fmt(move |f| {
            write!(f, "{}", ctx.display(self.ty()))?;
            if let Some(facets) = &self.facets
                && facets.has_displayable_content()
            {
                write!(f, " (")?;
                facets.fmt_with_prefix(&mut Vec::new(), ctx, f)?;
                write!(f, ")")?;
            }
            Ok(())
        })
    }
}

impl<'e> DisplayWith<dyn TypeEnv + 'e> for TypeInfo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>, env: &(dyn TypeEnv + 'e)) -> fmt::Result {
        let mut types = Vec::new();
        self.visit(&mut |ty| types.push(ty));
        let ctx = TypeDisplayContext::new(env, &types);
        self.display_with_context(&ctx).fmt(f)
    }
}

/// Limit on the size of [NarrowedFacets].
///
/// In order to avoid O(n^2) performance of things like x.a = 1; x.b = 2 ....
/// we cap the number of facets at one level.
///
/// Note that we don't cap the overall size of a [TypeInfo], merely the fanout at
/// each level. We may need to cap the overall size, if that becomes a problem.
const NARROWED_FACETS_LIMIT: usize = 50;

/// The facets one level down, bounded by [NARROWED_FACETS_LIMIT].
#[derive(Debug, Clone, PartialEq, Eq)]
struct NarrowedFacets(SmallMap<FacetKind, NarrowedFacet>);

/// Facets are kept in the order they were narrowed in, which follows the order in which the
/// bindings that narrow them are solved, so they compare equal in any order, as `PartialEq` does.
impl TypeEq for NarrowedFacets {
    fn type_eq(&self, other: &Self, ctx: &mut TypeEqCtx) -> bool {
        self.0.len() == other.0.len()
            && self.0.iter().all(|(facet, narrowed)| {
                other
                    .0
                    .get(facet)
                    .is_some_and(|other| narrowed.type_eq(other, ctx))
            })
    }
}

impl Default for NarrowedFacets {
    fn default() -> Self {
        Self(SmallMap::new())
    }
}

impl NarrowedFacets {
    fn insert(&mut self, facet: FacetKind, value: NarrowedFacet) {
        // Only insert if there is space, or if the key is already present (so we overwrite)
        if self.0.len() < NARROWED_FACETS_LIMIT || self.0.contains_key(&facet) {
            self.0.insert(facet, value);
        }
    }

    /// Returns true if this facets structure has any content that would be displayed.
    /// Empty `WithoutRoot` entries don't contribute to display output.
    fn has_displayable_content(&self) -> bool {
        self.0.iter().any(|(_, value)| match value {
            NarrowedFacet::Leaf(_) | NarrowedFacet::WithRoot(_, _) => true,
            NarrowedFacet::WithoutRoot { facets, .. } => facets.has_displayable_content(),
        })
    }

    fn add_narrow(&mut self, facet: &FacetKind, more_facets: &[FacetKind], ty: Type) {
        match self.0.get_mut(facet) {
            Some(narrowed_facet) => {
                narrowed_facet.add_narrow(more_facets, ty);
            }
            None => self.insert(facet.clone(), NarrowedFacet::new(more_facets, ty)),
        };
    }

    fn record_present(&mut self, facets: &Vec1<FacetKind>) {
        let Some((facet, rest)) = facets.split_first() else {
            unreachable!("facets is non-empty");
        };
        self.record_present_at(facet, rest);
    }

    fn record_present_at(&mut self, facet: &FacetKind, rest: &[FacetKind]) {
        self.0
            .entry(facet.clone())
            .or_insert_with(|| NarrowedFacet::WithoutRoot {
                completion_ty: None,
                facets: NarrowedFacets::default(),
                present: false,
            })
            .record_present(rest);
    }

    fn clear_index_narrows(&mut self, facets: &[FacetKind]) {
        match facets {
            [] => {
                self.0.retain(|k, _| !k.invalidate_on_unknown_assignment());
            }
            [facet, more_facets @ ..] => match self.0.get_mut(facet) {
                Some(narrowed_facet) => {
                    narrowed_facet.clear_index_narrows(more_facets);
                }
                _ => {}
            },
        }
    }

    fn update_for_assignment(
        &mut self,
        facet: &FacetKind,
        more_facets: &[FacetKind],
        ty: Option<Type>,
    ) {
        match more_facets {
            [] => {
                if let Some(ty) = ty {
                    self.insert(facet.clone(), NarrowedFacet::new(more_facets, ty));
                } else {
                    self.0.shift_remove(facet);
                }
            }
            [next_facet, remaining_facets @ ..] => {
                if let Some(narrowed_facet) = self.0.get_mut(facet) {
                    match narrowed_facet {
                        NarrowedFacet::Leaf(..) if let Some(ty) = ty => {
                            narrowed_facet.add_narrow(more_facets, ty);
                        }
                        NarrowedFacet::Leaf(..) => {}
                        NarrowedFacet::WithoutRoot { facets, .. }
                        | NarrowedFacet::WithRoot(_, facets) => {
                            facets.update_for_assignment(next_facet, remaining_facets, ty);
                        }
                    }
                } else if let Some(ty) = ty {
                    self.insert(facet.clone(), NarrowedFacet::new(more_facets, ty));
                }
                // ... else there is no existing narrow and no narrow type, so do nothing.
            }
        }
    }

    fn get(&self, facet: &FacetKind) -> Option<&NarrowedFacet> {
        self.0.get(facet)
    }

    fn of_narrow(facet: FacetKind, more_facets: &[FacetKind], ty: Type) -> Self {
        Self(smallmap! {facet => NarrowedFacet::new(more_facets, ty)})
    }

    fn ensure_completion_path(
        &mut self,
        facet: &FacetKind,
        rest: &[FacetKind],
        completion_ty: Option<Type>,
    ) {
        let entry = self.0.entry(facet.clone()).or_insert_with(|| {
            if rest.is_empty() {
                NarrowedFacet::WithoutRoot {
                    completion_ty: None,
                    facets: NarrowedFacets::default(),
                    present: false,
                }
            } else {
                let mut nested = NarrowedFacets::default();
                nested.ensure_completion_path(&rest[0], &rest[1..], completion_ty.clone());
                NarrowedFacet::WithoutRoot {
                    completion_ty: None,
                    facets: nested,
                    present: false,
                }
            }
        });

        if let Some((next, tail)) = rest.split_first() {
            entry.ensure_completion_child(next, tail, completion_ty);
        } else {
            entry.set_completion_ty(completion_ty);
        }
    }

    fn join(
        mut branches: Vec<Self>,
        union_types: &impl Fn(Vec<Type>) -> Type,
        is_subset_eq: &impl Fn(&Type, &Type) -> bool,
        env: &dyn TypeEnv,
        join_style: JoinStyle<FacetsBase<'_>>,
        written: Option<&WrittenFacets>,
        prefix: &[FacetKind],
    ) -> Option<Self> {
        match branches.len() {
            0 => None,
            1 => Some(branches.pop().unwrap()),
            _ => {
                // In a join of narrows of a base whose writes are known, a branch that lacks a
                // facet of the base that no branch wrote holds the base's facet, since the branches
                // only narrowed it. A branch can lack it when its value comes from an answer that a
                // cycle computed before the facet was known, such as the first answer of a loop's
                // head.
                let base = match (&join_style, written) {
                    (
                        JoinStyle::NarrowOf(FacetsBase {
                            narrowed: Some(base),
                            ..
                        }),
                        Some(written),
                    ) => Some((base, written)),
                    _ => None,
                };
                let first = &branches[0];
                let facets: SmallMap<_, _> = first
                    .0
                    .keys()
                    .chain(base.iter().flat_map(|(base, _)| {
                        base.0.keys().filter(|facet| !first.0.contains_key(*facet))
                    }))
                    .filter_map(|facet| {
                        let base_facet = base.and_then(|(base, written)| {
                            if written.writes(facet) {
                                None
                            } else {
                                base.get(facet)
                            }
                        });
                        // If a branch lacks this facet and the base cannot stand in for it, the
                        // join drops it.
                        let facet_branches = branches
                            .iter()
                            .map(|facets| facets.get(facet).or(base_facet).cloned())
                            .collect::<Option<Vec<_>>>()?;
                        let facet_style = join_style.map(|base| FacetBase {
                            narrowed: base.narrowed.as_ref().and_then(|f| f.get(facet)).cloned(),
                            flow: base.flow,
                        });
                        let (facet_style, written) = match written {
                            Some(written) => written.at(facet, facet_style),
                            None => (facet_style, None),
                        };
                        NarrowedFacet::join(
                            facet_branches,
                            union_types,
                            is_subset_eq,
                            env,
                            facet_style,
                            written,
                            Vec1::from_vec_push(prefix.to_vec(), facet.clone()),
                        )
                        .map(|narrowed_facet| (facet.clone(), narrowed_facet))
                    })
                    .collect();
                if facets.is_empty() {
                    None
                } else {
                    Some(Self(facets))
                }
            }
        }
    }

    fn fmt_with_prefix(
        &self,
        prefix: &mut Vec<FacetKind>,
        ctx: &TypeDisplayContext,
        f: &mut fmt::Formatter<'_>,
    ) -> fmt::Result {
        let mut first = true;
        for (facet, value) in self.0.iter() {
            // Skip WithoutRoot entries with no displayable content
            if matches!(value, NarrowedFacet::WithoutRoot { facets, .. } if !facets.has_displayable_content())
            {
                continue;
            }
            if first {
                first = false
            } else {
                write!(f, ", ")?;
            }
            match value {
                NarrowedFacet::Leaf(ty) => Self::fmt_type_with_label(prefix, facet, ty, ctx, f),
                NarrowedFacet::WithRoot(ty, facets) => {
                    Self::fmt_type_with_label(prefix, facet, ty, ctx, f)?;
                    if facets.has_displayable_content() {
                        write!(f, ", ")?;
                        facets.fmt_with_prefix_and_facet(prefix, facet, ctx, f)?;
                    }
                    Ok(())
                }
                NarrowedFacet::WithoutRoot { facets, .. } => {
                    facets.fmt_with_prefix_and_facet(prefix, facet, ctx, f)
                }
            }?;
        }
        Ok(())
    }

    fn fmt_with_prefix_and_facet<'a>(
        &self,
        prefix: &mut Vec<FacetKind>,
        facet: &'a FacetKind,
        ctx: &TypeDisplayContext,
        f: &mut fmt::Formatter<'_>,
    ) -> fmt::Result {
        prefix.push(facet.clone());
        self.fmt_with_prefix(prefix, ctx, f)?;
        prefix.pop();
        Ok(())
    }

    fn fmt_type_with_label(
        prefix: &[FacetKind],
        facet: &FacetKind,
        ty: &Type,
        ctx: &TypeDisplayContext,
        f: &mut fmt::Formatter<'_>,
    ) -> fmt::Result {
        write!(
            f,
            "_{}{}: {}",
            prefix.iter().join(""),
            facet,
            ctx.display(ty)
        )
    }
}

impl Visit<Type> for NarrowedFacets {
    fn recurse<'a>(&'a self, f: &mut dyn FnMut(&'a Type)) {
        let facets = &self.0;
        facets.values().for_each(|value| {
            value.visit(f);
        })
    }
}

impl VisitMut<Type> for NarrowedFacets {
    fn recurse_mut(&mut self, f: &mut dyn FnMut(&mut Type)) {
        let facets = &mut self.0;
        facets.values_mut().for_each(|value| {
            value.visit_mut(f);
        })
    }
}

/// A `NarrowedFacet` represents a single facet within a tree of narrowed
/// facets. The facet itself may or may not be narrowed, and it may or
/// may not have any sub-facets (but at least one must be the case, or it
/// wouldn't be in the tree at all)
#[derive(Debug, Clone, Visit, VisitMut, PartialEq, Eq, TypeEq)]
enum NarrowedFacet {
    /// This facet is narrowed, and has no narrowed sub-facet (Leaf)
    Leaf(Type),
    /// This facet is narrowed, and has one or more narrowed sub-facet (WithRoot)
    WithRoot(Type, NarrowedFacets),
    /// This facet has no narrowed value, but carries auxiliary facet state.
    WithoutRoot {
        completion_ty: Option<Type>,
        facets: NarrowedFacets,
        present: bool,
    },
}

impl NarrowedFacet {
    fn new(facets: &[FacetKind], ty: Type) -> Self {
        match facets {
            [] => Self::Leaf(ty),
            [facet, more_facets @ ..] => Self::WithoutRoot {
                completion_ty: None,
                facets: NarrowedFacets::of_narrow((*facet).clone(), more_facets, ty),
                present: false,
            },
        }
    }

    fn add_narrow(&mut self, facets: &[FacetKind], narrowed_ty: Type) {
        // Take ownership of self so we can destructure it and potentially change enum variants.
        let mut current = NarrowedFacet::Leaf(Type::None);
        mem::swap(self, &mut current);
        *self = current.with_narrow(facets, narrowed_ty)
    }

    fn record_present(&mut self, facets: &[FacetKind]) {
        let mut current = NarrowedFacet::Leaf(Type::None);
        mem::swap(self, &mut current);
        *self = current.with_present(facets);
    }

    fn with_present(self, facets: &[FacetKind]) -> Self {
        match facets {
            [] => match self {
                Self::WithoutRoot {
                    completion_ty,
                    facets,
                    ..
                } => Self::WithoutRoot {
                    completion_ty,
                    facets,
                    present: true,
                },
                Self::Leaf(_) | Self::WithRoot(_, _) => self,
            },
            [facet, more_facets @ ..] => match self {
                Self::WithRoot(root_ty, mut nested) => {
                    nested.record_present_at(facet, more_facets);
                    Self::WithRoot(root_ty, nested)
                }
                Self::WithoutRoot {
                    completion_ty,
                    mut facets,
                    present,
                } => {
                    facets.record_present_at(facet, more_facets);
                    Self::WithoutRoot {
                        completion_ty,
                        facets,
                        present,
                    }
                }
                Self::Leaf(root_ty) => {
                    let mut nested = NarrowedFacets::default();
                    nested.record_present_at(facet, more_facets);
                    Self::WithRoot(root_ty, nested)
                }
            },
        }
    }

    fn implies_presence(&self) -> bool {
        matches!(
            self,
            Self::Leaf(_) | Self::WithRoot(..) | Self::WithoutRoot { present: true, .. }
        )
    }

    fn clear_index_narrows(&mut self, facets: &[FacetKind]) {
        match self {
            Self::Leaf(_) => {}
            Self::WithRoot(_, narrowed_facets)
            | Self::WithoutRoot {
                facets: narrowed_facets,
                ..
            } => narrowed_facets.clear_index_narrows(facets),
        }
    }

    fn with_narrow(self, facets: &[FacetKind], narrowed_ty: Type) -> Self {
        match facets {
            [] => match self {
                Self::Leaf(_) => Self::Leaf(narrowed_ty),
                Self::WithRoot(_, narrowed_facets)
                | Self::WithoutRoot {
                    facets: narrowed_facets,
                    ..
                } => Self::WithRoot(narrowed_ty, narrowed_facets),
            },
            [facet, more_facets @ ..] => match self {
                Self::Leaf(root_ty) => {
                    let narrowed_facets =
                        NarrowedFacets::of_narrow((*facet).clone(), more_facets, narrowed_ty);
                    Self::WithRoot(root_ty, narrowed_facets)
                }
                Self::WithoutRoot {
                    mut facets,
                    present,
                    ..
                } => {
                    facets.add_narrow(facet, more_facets, narrowed_ty);
                    Self::WithoutRoot {
                        completion_ty: None,
                        facets,
                        present,
                    }
                }
                Self::WithRoot(root_ty, mut narrowed_facets) => {
                    narrowed_facets.add_narrow(facet, more_facets, narrowed_ty);
                    Self::WithRoot(root_ty, narrowed_facets)
                }
            },
        }
    }

    fn set_completion_ty(&mut self, ty: Option<Type>) {
        if let NarrowedFacet::WithoutRoot { completion_ty, .. } = self {
            *completion_ty = ty;
        }
    }

    fn ensure_completion_child(
        &mut self,
        facet: &FacetKind,
        rest: &[FacetKind],
        completion_ty: Option<Type>,
    ) {
        match self {
            Self::Leaf(root_ty) => {
                let mut nested = NarrowedFacets::default();
                nested.ensure_completion_path(facet, rest, completion_ty);
                *self = Self::WithRoot(root_ty.clone(), nested);
            }
            Self::WithRoot(_, nested) => {
                nested.ensure_completion_path(facet, rest, completion_ty);
            }
            Self::WithoutRoot { facets, .. } => {
                facets.ensure_completion_path(facet, rest, completion_ty);
            }
        }
    }

    fn join(
        branches: Vec<Self>,
        union_types: &impl Fn(Vec<Type>) -> Type,
        is_subset_eq: &impl Fn(&Type, &Type) -> bool,
        env: &dyn TypeEnv,
        join_style: JoinStyle<FacetBase<'_>>,
        written: Option<&WrittenFacets>,
        path: Vec1<FacetKind>,
    ) -> Option<Self> {
        fn monadic_push_option<T>(acc: &mut Option<Vec<T>>, item: Option<T>) {
            match item {
                None => *acc = None,
                Some(item) => {
                    if let Some(acc) = acc {
                        acc.push(item)
                    }
                }
            }
        }
        let all_present = branches.iter().all(Self::implies_presence);
        let mut ty_branches = Some(Vec::with_capacity(branches.len()));
        let mut facets_branches = Some(Vec::with_capacity(branches.len()));
        for branch in branches {
            let (ty, facets) = match branch {
                Self::WithRoot(ty, facets) => (Some(ty), Some(facets)),
                Self::Leaf(ty) => (Some(ty), None),
                Self::WithoutRoot { facets, .. } => (None, Some(facets)),
            };
            monadic_push_option(&mut ty_branches, ty);
            monadic_push_option(&mut facets_branches, facets);
            if !all_present && matches!((&ty_branches, &facets_branches), (None, None)) {
                return None;
            }
        }
        let ty = ty_branches.map(|tys| {
            // Where the base does not narrow the facet, the facet's own type in the base is what
            // the branches narrowed, so the join simplifies against it as a join of a name does.
            let join_style = join_style.map(|base| match &base.narrowed {
                Some(NarrowedFacet::WithRoot(ty, _) | NarrowedFacet::Leaf(ty)) => ty.clone(),
                Some(NarrowedFacet::WithoutRoot { .. }) | None => base.flow.unnarrowed(&path),
            });
            join_types(tys, union_types, is_subset_eq, env, join_style)
        });
        let facets = facets_branches.and_then(|branches| {
            NarrowedFacets::join(
                branches,
                union_types,
                is_subset_eq,
                env,
                join_style.map(|base| FacetsBase {
                    narrowed: base.narrowed.as_ref().and_then(|facet| match facet {
                        NarrowedFacet::WithRoot(_, facets)
                        | NarrowedFacet::WithoutRoot { facets, .. } => Some(facets.clone()),
                        NarrowedFacet::Leaf(_) => None,
                    }),
                    flow: base.flow,
                }),
                written,
                &path,
            )
        });
        match (ty, facets) {
            (None, None) if all_present => Some(Self::WithoutRoot {
                completion_ty: None,
                facets: NarrowedFacets::default(),
                present: true,
            }),
            (None, None) => None,
            (Some(ty), None) => Some(Self::Leaf(ty)),
            (Some(ty), Some(facets)) => Some(Self::WithRoot(ty, facets)),
            (None, Some(facets)) => Some(Self::WithoutRoot {
                completion_ty: None,
                facets,
                present: all_present,
            }),
        }
    }
}

/// Join types. The result is typically a union, but if we have a base type available (which
/// occurs when the join is from control flow and there was a type before the branch), we
/// may be able to get a better result.
fn join_types(
    types: Vec<Type>,
    union_types: &impl Fn(Vec<Type>) -> Type,
    is_subset_eq: &impl Fn(&Type, &Type) -> bool,
    env: &dyn TypeEnv,
    join_style: JoinStyle<Type>,
) -> Type {
    match join_style {
        JoinStyle::SimpleMerge => union_types(dedup_compatible_type_vars(types, env)),
        JoinStyle::NarrowOf(base_ty) => {
            join_types_impl(types, base_ty, true, union_types, is_subset_eq, env)
        }
        JoinStyle::ReassignmentOf(base_ty) => {
            join_types_impl(types, base_ty, false, union_types, is_subset_eq, env)
        }
    }
}

/// Given a base flow type and a naive join of control flow branches, try to simplify
/// the join.
/// - If the base type is `Any`, and `Any` is still present in the join, just use `Any`.
///   This avoids creating union types like `Any | int` on gradual code that assigns or
///   narrows a gradually-typed variable. We only do this for explicit and implicit any;
///   `TypeInfo::join` handles unchanged error-derived Any in whole-name narrow-only joins.
/// - If the merge involves only narrows of base *and* the base type is a subset
///   of the resulting union, simplify the union. This would not be needed if we
///   had general union simplification, but it is useful today because:
///   - general union simplification is quadratic given our current architecture
///   - but this particular simplification is linear, since we have an initial guess
///   - the simplified join types are much more readable and performant downstream
fn join_types_impl(
    types: Vec<Type>,
    base_ty: Type,
    is_narrow: bool,
    union_types: &impl Fn(Vec<Type>) -> Type,
    is_subset_eq: &impl Fn(&Type, &Type) -> bool,
    env: &dyn TypeEnv,
) -> Type {
    if matches!(base_ty, Type::Any(AnyStyle::Explicit | AnyStyle::Implicit))
        && types.iter().any(|t| t.is_any())
    {
        base_ty
    } else if is_narrow && !base_ty.is_any() {
        // Check for the case where `base_ty` is directly in the merge before doing
        // a subset check. We do this to avoid the possibility of pinning a `Var` to
        // itself inside the join (which at one point caused a stack overflow).
        if types.iter().any(|t| t == &base_ty) {
            base_ty
        } else {
            let joined_ty = union_types(types);
            // If `base_ty` is a subset of a single member of the join, that member is at least
            // as precise, so keep the join. This matters when the subset check is vacuous:
            // `type[object]` is assignable to `type[C]` if `C` extends `Any`. It doesn't hold
            // for a join containing `Any`, which every type is a subset of.
            let within_one_member = || {
                !joined_ty.any(Type::is_any)
                    && match &joined_ty {
                        Type::Union(u) => u.members.iter().any(|ty| is_subset_eq(&base_ty, ty)),
                        _ => true,
                    }
            };
            // `Any` is a subset of every type, and every type is a subset of `Any`, so a member
            // that is `Any` on either side matches only `Any`: with `x: Unknown | None`, branches
            // that all narrow `x` to `Unknown` join to `Unknown`, not to the base.
            let is_subset = if base_ty.any(Type::is_any) || joined_ty.any(Type::is_any) {
                fn members(ty: &Type) -> &[Type] {
                    match ty {
                        Type::Union(u) => &u.members,
                        _ => slice::from_ref(ty),
                    }
                }
                members(&base_ty).iter().all(|base| {
                    members(&joined_ty).iter().any(|joined| {
                        if base.is_any() || joined.is_any() {
                            base.is_any() && joined.is_any()
                        } else {
                            is_subset_eq(base, joined)
                        }
                    })
                })
            } else {
                is_subset_eq(&base_ty, &joined_ty)
            };
            if is_subset && !within_one_member() {
                base_ty
            } else {
                joined_ty
            }
        }
    } else {
        union_types(dedup_compatible_type_vars(types, env))
    }
}

/// Deduplicate TypeVars that have the same short name, restriction, variance, and default.
/// When duplicates are found, the first TypeVar encountered is kept.
fn dedup_compatible_type_vars(mut types: Vec<Type>, env: &dyn TypeEnv) -> Vec<Type> {
    let mut seen_type_vars: Vec<TypeVar> = Vec::new();
    types.retain(|ty| {
        if let Type::TypeVar(tv) = ty {
            // Two declarations that both leave out a bound, a default or a variance agree on it
            // without solving it.
            if seen_type_vars.iter().any(|seen| {
                let (seen_decl, decl) = (seen.decl(), tv.decl());
                seen.name(env) == tv.name(env)
                    && (!(seen_decl.has_variance || decl.has_variance)
                        || seen.variance(env) == tv.variance(env))
                    && (seen_decl.restriction_kind == RestrictionKind::Unrestricted
                        && decl.restriction_kind == RestrictionKind::Unrestricted
                        || seen.restriction(env) == tv.restriction(env))
                    && (!(seen_decl.has_default || decl.has_default)
                        || seen.default(env) == tv.default(env))
            }) {
                return false;
            }
            seen_type_vars.push(*tv);
        }
        true
    });
    types
}

#[cfg(test)]
mod tests {
    use pyrefly_util::display::DisplayWithCtx;
    use ruff_python_ast::name::Name;
    use vec1::Vec1;

    use crate::class::ClassType;
    use crate::display::tests::fake_class;
    use crate::equality::TypeEq;
    use crate::equality::TypeEqCtx;
    use crate::facet::FacetKind;
    use crate::test_type_env::TestTypeEnv;
    use crate::type_info::JoinBase;
    use crate::type_info::JoinStyle;
    use crate::type_info::TypeInfo;
    use crate::type_info::WrittenFacets;
    use crate::types::TArgs;
    use crate::types::Type;

    fn fake_class_type(env: &TestTypeEnv, class_name: &str) -> Type {
        Type::ClassType(ClassType::new(
            fake_class(env, class_name, "class_defs_module", 5),
            TArgs::default(),
        ))
    }

    #[test]
    fn test_type_eq_ignores_facet_order() {
        let env = TestTypeEnv::new();
        let x = || FacetKind::Attribute(Name::new_static("x"));
        let y = || FacetKind::Attribute(Name::new_static("y"));
        let z = || FacetKind::Attribute(Name::new_static("z"));
        let narrowed = |order: &[Vec1<FacetKind>]| {
            order.iter().fold(
                TypeInfo::of_ty(fake_class_type(&env, "Foo")),
                |info, facets| info.with_narrow(facets, fake_class_type(&env, "Bar")),
            )
        };
        let xy = Vec1::from_vec_push(vec![x()], y());
        let xz = Vec1::from_vec_push(vec![x()], z());
        let one = narrowed(&[Vec1::new(x()), Vec1::new(y()), xy.clone(), xz.clone()]);
        let other = narrowed(&[Vec1::new(y()), xz, Vec1::new(x()), xy]);
        assert_ne!(
            one.display_with(&env).to_string(),
            other.display_with(&env).to_string(),
            "the facets should be kept in different orders, at the top level and one level down"
        );
        assert!(
            one.type_eq(&other, &mut TypeEqCtx::default()),
            "the same facets in different orders should be equal"
        );
        let fewer = narrowed(&[Vec1::new(y()), Vec1::new(x())]);
        assert!(
            !one.type_eq(&fewer, &mut TypeEqCtx::default()),
            "facets that differ should not be equal"
        );
    }

    #[test]
    fn test_type_info_one_level_only() {
        let env = TestTypeEnv::new();
        let x = || FacetKind::Attribute(Name::new_static("x"));
        let y = || FacetKind::Attribute(Name::new_static("y"));
        let mut type_info = TypeInfo::of_ty(fake_class_type(&env, "Foo"));
        assert_eq!(type_info.display_with(&env).to_string(), "Foo");
        type_info.add_narrow(&Vec1::new(x()), fake_class_type(&env, "Bar"));
        assert_eq!(type_info.display_with(&env).to_string(), "Foo (_.x: Bar)");
        type_info.add_narrow(&Vec1::new(y()), fake_class_type(&env, "Baz"));
        assert_eq!(
            type_info.display_with(&env).to_string(),
            "Foo (_.x: Bar, _.y: Baz)"
        );
    }

    #[test]
    fn test_type_info_adding_sub_facets() {
        let env = TestTypeEnv::new();
        let x = || FacetKind::Attribute(Name::new_static("x"));
        let y = || FacetKind::Attribute(Name::new_static("y"));
        let z = || FacetKind::Attribute(Name::new_static("z"));
        let mut type_info = TypeInfo::of_ty(fake_class_type(&env, "Foo"));
        type_info.add_narrow(&Vec1::new(x()), fake_class_type(&env, "Bar"));
        type_info.add_narrow(
            &Vec1::from_vec_push(vec![x()], y()),
            fake_class_type(&env, "Baz"),
        );
        assert_eq!(
            type_info.display_with(&env).to_string(),
            "Foo (_.x: Bar, _.x.y: Baz)"
        );
        type_info.add_narrow(
            &Vec1::from_vec_push(vec![x()], z()),
            fake_class_type(&env, "Qux"),
        );
        assert_eq!(
            type_info.display_with(&env).to_string(),
            "Foo (_.x: Bar, _.x.y: Baz, _.x.z: Qux)"
        );
        type_info.add_narrow(
            &Vec1::from_vec_push(vec![x(), y()], x()),
            fake_class_type(&env, "Foo"),
        );
        assert_eq!(
            type_info.display_with(&env).to_string(),
            "Foo (_.x: Bar, _.x.y: Baz, _.x.y.x: Foo, _.x.z: Qux)"
        );
    }

    #[test]
    fn test_type_info_creating_subtrees_and_narrowing_roots() {
        let env = TestTypeEnv::new();
        let x = || FacetKind::Attribute(Name::new_static("x"));
        let y = || FacetKind::Attribute(Name::new_static("y"));
        let z = || FacetKind::Attribute(Name::new_static("z"));
        let w = || FacetKind::Attribute(Name::new_static("w"));
        let mut type_info = TypeInfo::of_ty(fake_class_type(&env, "Foo"));
        type_info.add_narrow(
            &Vec1::from_vec_push(vec![x(), y()], z()),
            fake_class_type(&env, "Bar"),
        );
        assert_eq!(
            type_info.display_with(&env).to_string(),
            "Foo (_.x.y.z: Bar)"
        );
        type_info.add_narrow(
            &Vec1::from_vec_push(vec![x(), y()], w()),
            fake_class_type(&env, "Baz"),
        );
        assert_eq!(
            type_info.display_with(&env).to_string(),
            "Foo (_.x.y.z: Bar, _.x.y.w: Baz)"
        );
        type_info.add_narrow(
            &Vec1::from_vec_push(vec![x()], y()),
            fake_class_type(&env, "Qux"),
        );
        assert_eq!(
            type_info.display_with(&env).to_string(),
            "Foo (_.x.y: Qux, _.x.y.z: Bar, _.x.y.w: Baz)"
        );
    }

    #[test]
    fn test_type_info_overwiting_existing_narrows() {
        let env = TestTypeEnv::new();
        let x = || FacetKind::Attribute(Name::new_static("x"));
        let y = || FacetKind::Attribute(Name::new_static("y"));
        let z = || FacetKind::Attribute(Name::new_static("z"));
        let mut type_info = TypeInfo::of_ty(fake_class_type(&env, "Foo"));
        type_info.add_narrow(
            &Vec1::from_vec_push(vec![x(), y()], z()),
            fake_class_type(&env, "Bar"),
        );
        type_info.add_narrow(
            &Vec1::from_vec_push(vec![x()], y()),
            fake_class_type(&env, "Qux"),
        );
        assert_eq!(
            type_info.display_with(&env).to_string(),
            "Foo (_.x.y: Qux, _.x.y.z: Bar)"
        );
        type_info.add_narrow(
            &Vec1::from_vec_push(vec![x()], y()),
            fake_class_type(&env, "Qux1"),
        );
        assert_eq!(
            type_info.display_with(&env).to_string(),
            "Foo (_.x.y: Qux1, _.x.y.z: Bar)"
        );
        type_info.add_narrow(
            &Vec1::from_vec_push(vec![x(), y()], z()),
            fake_class_type(&env, "Bar1"),
        );
        assert_eq!(
            type_info.display_with(&env).to_string(),
            "Foo (_.x.y: Qux1, _.x.y.z: Bar1)"
        );
    }

    #[test]
    fn test_type_info_empty_join() {
        let env = TestTypeEnv::new();
        let type_info = TypeInfo::join(
            Vec::new(),
            &|ts| {
                if ts.is_empty() {
                    fake_class_type(&env, "Never")
                } else {
                    fake_class_type(&env, "FakeUnionType")
                }
            },
            &|_, _| false,
            &env,
            JoinStyle::SimpleMerge,
            None,
        );
        assert_eq!(type_info.display_with(&env).to_string(), "Never");
    }

    #[test]
    fn test_type_info_invalidating_prefix() {
        let env = TestTypeEnv::new();
        let x = || FacetKind::Attribute(Name::new_static("x"));
        let y = || FacetKind::Attribute(Name::new_static("y"));
        let idx0 = || FacetKind::Index(0);
        let idx1 = || FacetKind::Index(1);
        let z = || FacetKind::Attribute(Name::new_static("z"));
        let mut type_info = TypeInfo::of_ty(fake_class_type(&env, "Foo"));
        type_info.add_narrow(
            &Vec1::from_vec_push(vec![x()], y()),
            fake_class_type(&env, "Bar"),
        );
        type_info.add_narrow(
            &Vec1::from_vec_push(vec![x(), y(), idx0()], z()),
            fake_class_type(&env, "Bar"),
        );
        type_info.add_narrow(
            &Vec1::from_vec_push(vec![x(), y(), idx1()], z()),
            fake_class_type(&env, "Bar"),
        );
        assert_eq!(
            type_info.display_with(&env).to_string(),
            "Foo (_.x.y: Bar, _.x.y[0].z: Bar, _.x.y[1].z: Bar)"
        );
        // x has no narrowed indexes, so do nothing
        type_info.invalidate_all_indexes_for_assignment(&[x()]);
        assert_eq!(
            type_info.display_with(&env).to_string(),
            "Foo (_.x.y: Bar, _.x.y[0].z: Bar, _.x.y[1].z: Bar)"
        );
        // this path doesn't have any narrowing, so do nothing
        type_info.invalidate_all_indexes_for_assignment(&[x(), z()]);
        assert_eq!(
            type_info.display_with(&env).to_string(),
            "Foo (_.x.y: Bar, _.x.y[0].z: Bar, _.x.y[1].z: Bar)"
        );
        // this clears the narrowing for both x.y[0] and x.y[1], but not x.y
        type_info.invalidate_all_indexes_for_assignment(&[x(), y()]);
        assert_eq!(type_info.display_with(&env).to_string(), "Foo (_.x.y: Bar)");
    }

    #[test]
    fn test_type_info_do_not_invalidate_parent() {
        let env = TestTypeEnv::new();
        let x = || FacetKind::Attribute(Name::new_static("x"));
        let y = || FacetKind::Key("y".to_owned());
        let mut type_info = TypeInfo::of_ty(fake_class_type(&env, "Foo"));
        type_info.add_narrow(
            &Vec1::from_vec_push(Vec::new(), x()),
            fake_class_type(&env, "Bar"),
        );
        assert_eq!(type_info.display_with(&env).to_string(), "Foo (_.x: Bar)");
        type_info.update_for_assignment(
            &Vec1::from_vec_push(vec![x()], y()),
            Some(fake_class_type(&env, "Baz")),
        );
        assert_eq!(
            type_info.display_with(&env).to_string(),
            "Foo (_.x: Bar, _.x[\"y\"]: Baz)"
        );
    }

    /// Join `branches` as narrows of `base`, with the facets in `written` written since it. Every
    /// type counts as a subset of every other, so that only the join style decides whether the join
    /// of a facet simplifies to the base's facet. A facet that `base` does not narrow has the type
    /// `Unnarrowed` there.
    fn join_narrows(
        env: &TestTypeEnv,
        branches: Vec<TypeInfo>,
        base: &TypeInfo,
        written: &WrittenFacets,
    ) -> String {
        TypeInfo::join(
            branches,
            &|ts| Type::union(ts),
            &|_, _| true,
            env,
            JoinStyle::NarrowOf(JoinBase {
                info: base,
                facet_ty: &|_, _| fake_class_type(env, "Unnarrowed"),
            }),
            Some(written),
        )
        .display_with(env)
        .to_string()
    }

    #[test]
    fn test_type_info_join_facet_unnarrowed_in_base() {
        let env = TestTypeEnv::new();
        let x = || FacetKind::Attribute(Name::new_static("x"));
        let narrowed = |class_name: &str| {
            let mut type_info = TypeInfo::of_ty(fake_class_type(&env, "Foo"));
            type_info.add_narrow(&Vec1::new(x()), fake_class_type(&env, class_name));
            type_info
        };
        let base = TypeInfo::of_ty(fake_class_type(&env, "Foo"));
        let branches = || vec![narrowed("Bar"), narrowed("Unnarrowed")];
        // A facet the base does not narrow joins as a narrow of its type in the base, which a
        // branch that leaves the facet as it was keeps.
        assert_eq!(
            join_narrows(&env, branches(), &base, &WrittenFacets::default()),
            "Foo (_.x: Unnarrowed)"
        );
        // A written facet joins as a reassignment of its type in the base.
        let mut written = WrittenFacets::default();
        written.add(&Vec1::new(x()));
        assert_eq!(
            join_narrows(&env, branches(), &base, &written),
            "Foo (_.x: Bar | Unnarrowed)"
        );
    }

    #[test]
    fn test_type_info_join_written_facet() {
        let env = TestTypeEnv::new();
        let x = || FacetKind::Attribute(Name::new_static("x"));
        let y = || FacetKind::Attribute(Name::new_static("y"));
        let narrowed = |class_name: &str| {
            let mut type_info = TypeInfo::of_ty(fake_class_type(&env, "Foo"));
            type_info.add_narrow(&Vec1::new(x()), fake_class_type(&env, class_name));
            type_info
        };
        let base = narrowed("Bar");
        let branches = || vec![narrowed("Bar"), narrowed("Baz")];
        // A facet the branches only narrowed joins as a narrow of the base's facet.
        assert_eq!(
            join_narrows(&env, branches(), &base, &WrittenFacets::default()),
            "Foo (_.x: Bar)"
        );
        // A written facet joins as a reassignment of the base's facet.
        let mut written = WrittenFacets::default();
        written.add(&Vec1::new(x()));
        assert_eq!(
            join_narrows(&env, branches(), &base, &written),
            "Foo (_.x: Bar | Baz)"
        );
        // A write below a facet leaves the facet itself a narrow.
        let mut written = WrittenFacets::default();
        written.add(&Vec1::from_vec_push(vec![x()], y()));
        assert_eq!(
            join_narrows(&env, branches(), &base, &written),
            "Foo (_.x: Bar)"
        );
    }

    #[test]
    fn test_type_info_join_written_items() {
        let env = TestTypeEnv::new();
        let x = || FacetKind::Attribute(Name::new_static("x"));
        let idx0 = || FacetKind::Index(0);
        let narrowed = |class_name: &str| {
            let mut type_info = TypeInfo::of_ty(fake_class_type(&env, "Foo"));
            type_info.add_narrow(&Vec1::new(x()), fake_class_type(&env, class_name));
            type_info.add_narrow(&Vec1::new(idx0()), fake_class_type(&env, class_name));
            type_info
        };
        let base = narrowed("Bar");
        let branches = || vec![narrowed("Bar"), narrowed("Baz")];
        // A write through an unknown index covers every index, but no attribute.
        let mut written = WrittenFacets::default();
        written.add_items(&[]);
        assert_eq!(
            join_narrows(&env, branches(), &base, &written),
            "Foo (_.x: Bar, _[0]: Bar | Baz)"
        );
        let mut written = WrittenFacets::default();
        written.add_all();
        assert_eq!(
            join_narrows(&env, branches(), &base, &written),
            "Foo (_.x: Bar | Baz, _[0]: Bar | Baz)"
        );
    }
}
