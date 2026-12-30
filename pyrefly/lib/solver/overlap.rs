/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! Relations used when checking overload declarations, not when resolving a call.
//! Shadowing requires coverage of every input. An unsafe overlap needs just one
//! common call and incompatible returns. Each query starts a fresh subset check.

use pyrefly_python::dunder;
use pyrefly_types::callable::Param;
use pyrefly_types::callable::Params;
use pyrefly_types::callable::Required;
use pyrefly_types::known_class::KnownClass;
use pyrefly_types::type_var::Restriction;
use pyrefly_types::types::Type;
use starlark_map::small_set::SmallSet;

use crate::alt::answers::LookupAnswer;
use crate::alt::types::class_metadata::ProtocolMetadata;
use crate::solver::solver::Solver;
use crate::solver::solver::Subset;
use crate::solver::solver::SubsetError;
use crate::solver::subset::ParamListCheck;
use crate::solver::subset::all;
use crate::solver::subset::any;
use crate::solver::type_order::TypeOrder;

/// The class of a proven common overload call.
#[derive(Clone, Copy, Debug)]
pub(crate) enum OverloadInputOverlap {
    Regular,
    EmptyVariadic,
}

impl Solver {
    /// Check coverage without treating open TypedDict payload subtyping as literal-keyword coverage.
    pub(crate) fn overload_inputs_covered<Ans: LookupAnswer>(
        &self,
        first: &Params,
        second: &Params,
        type_order: TypeOrder<Ans>,
    ) -> bool {
        let (Params::List(first), Params::List(second)) = (first, second) else {
            return false;
        };
        self.subset(type_order)
            .covers_overload_param_lists(first.items(), second.items())
    }

    /// Conservatively check for common finite calls using ordinary type comparison.
    pub(crate) fn overload_inputs_overlap<Ans: LookupAnswer>(
        &self,
        first: &Params,
        second: &Params,
        type_order: TypeOrder<Ans>,
    ) -> Option<OverloadInputOverlap> {
        let (Params::List(first), Params::List(second)) = (first, second) else {
            return None;
        };
        self.subset(type_order)
            .overlaps_param_lists(first.items(), second.items())
    }
}

impl<Ans: LookupAnswer> Subset<'_, '_, Ans> {
    /// Prove overlap using finite calls that omit defaults and variadic arguments. Each witness
    /// is lowered from one signature alone; `compare_param_list` owns all matching between them.
    /// Calls needing optional arguments or additional required keywords from both signatures can
    /// be missed. Unpacked variadics are left unchecked.
    pub(crate) fn overlaps_param_lists(
        &mut self,
        first: &[Param],
        second: &[Param],
    ) -> Option<OverloadInputOverlap> {
        if first
            .iter()
            .chain(second)
            .any(|p| matches!(p.as_type(), Type::Unpack(..)))
        {
            return None;
        }
        let types = first
            .iter()
            .chain(second)
            .map(Param::as_type)
            .collect::<Vec<_>>();
        for (accepts, source) in [(first, second), (second, first)] {
            let required = source
                .iter()
                .filter(|p| {
                    matches!(
                        p,
                        Param::PosOnly(_, _, Required::Required)
                            | Param::Pos(_, _, Required::Required)
                            | Param::KwOnly(_, _, Required::Required)
                    )
                })
                .collect::<Vec<_>>();
            let min_positional = required
                .iter()
                .take_while(|p| matches!(p, Param::PosOnly(..)))
                .count();
            let max_positional = required
                .iter()
                .take_while(|p| matches!(p, Param::PosOnly(..) | Param::Pos(..)))
                .count();
            for positional in min_positional..=max_positional {
                let witness = required
                    .iter()
                    .enumerate()
                    .map(|(i, p)| match p {
                        Param::Pos(_, ty, _) if i < positional => {
                            Param::PosOnly(None, ty.clone(), Required::Required)
                        }
                        Param::Pos(name, ty, _) => {
                            Param::KwOnly(name.clone(), ty.clone(), Required::Required)
                        }
                        p => (**p).clone(),
                    })
                    .collect::<Vec<_>>();
                // Required-only witnesses without unpacked parameters make shape matching type-independent.
                // Reject impossible bindings before probing potentially expensive input types.
                if self
                    .compare_param_list(
                        accepts,
                        &witness,
                        ParamListCheck::LiteralCalls,
                        |_, _, _| Ok(()),
                    )
                    .is_err()
                {
                    continue;
                }
                if self.probe_reachable(&types, |me| {
                    me.compare_param_list(
                        accepts,
                        &witness,
                        ParamListCheck::LiteralCalls,
                        Self::is_overlapping_type,
                    )
                    .map_err(|e| e.error)
                }) {
                    return Some(self.classify_variadic_overlap(first, second));
                }
            }
        }
        None
    }

    /// With matching fixed contracts, comparable tail types establish nonempty-tail overlap.
    /// Otherwise the existing empty-tail witness is lower-confidence evidence, not proof that
    /// every nonempty call is impossible.
    fn classify_variadic_overlap(
        &mut self,
        first: &[Param],
        second: &[Param],
    ) -> OverloadInputOverlap {
        // A generic tail may become comparable after receiver or call specialization.
        if first
            .iter()
            .chain(second)
            .filter(|param| matches!(param, Param::Varargs(..) | Param::Kwargs(..)))
            .any(|param| {
                param
                    .as_type()
                    .any(|ty| matches!(ty, Type::Quantified(_) | Type::Var(_)))
            })
        {
            return OverloadInputOverlap::Regular;
        }
        let first_args = first.iter().find_map(|p| match p {
            Param::Varargs(_, ty) => Some(ty),
            _ => None,
        });
        let second_args = second.iter().find_map(|p| match p {
            Param::Varargs(_, ty) => Some(ty),
            _ => None,
        });
        let first_keywords = first.iter().find_map(|p| match p {
            Param::Kwargs(_, ty) => Some(ty),
            _ => None,
        });
        let second_keywords = second.iter().find_map(|p| match p {
            Param::Kwargs(_, ty) => Some(ty),
            _ => None,
        });
        if (first_args.is_none() && first_keywords.is_none())
            || (second_args.is_none() && second_keywords.is_none())
            || !first
                .iter()
                .filter(|p| !matches!(p, Param::Varargs(..) | Param::Kwargs(..)))
                .eq(second
                    .iter()
                    .filter(|p| !matches!(p, Param::Varargs(..) | Param::Kwargs(..))))
        {
            return OverloadInputOverlap::Regular;
        }
        for (first, second) in [(first_args, second_args), (first_keywords, second_keywords)] {
            if let (Some(first), Some(second)) = (first, second)
                && self.is_overlapping_type(first, second).is_ok()
            {
                return OverloadInputOverlap::Regular;
            }
        }
        OverloadInputOverlap::EmptyVariadic
    }

    /// Comparable union arms provide a common input. Unrelated nominal classes are not searched
    /// for hypothetical multiple-inheritance subclasses, and no general intersection is solved.
    fn is_overlapping_type(&mut self, got: &Type, want: &Type) -> Result<(), SubsetError> {
        let got_members = got.clone().into_unions();
        let want_members = want.clone().into_unions();
        any(got_members.iter(), |got| {
            any(want_members.iter(), |want| {
                if matches!(got, Type::Never(_)) || matches!(want, Type::Never(_)) {
                    return Err(SubsetError::Other);
                }
                if self.probe_reachable(&[got, want], |me| me.is_subset_eq(got, want))
                    || self.probe_reachable(&[got, want], |me| me.is_subset_eq(want, got))
                {
                    Ok(())
                } else {
                    Err(SubsetError::Other)
                }
            })
        })
    }

    /// Input coverage concerns the literal call surface, not assignability of unpacked payloads.
    /// The callable materializes raw input types; this relation also materializes expanded TD fields.
    pub(crate) fn covers_overload_param_lists(
        &mut self,
        first: &[Param],
        second: &[Param],
    ) -> bool {
        // Ordinary materialization can retain gradual bounds, and deferred aliases may expose
        // Any only after lookup. Neither provides evidence for universal input coverage.
        let type_order = self.type_order;
        let materialize_for_coverage = |ty: &Type| {
            let materialized = ty.materialize(&type_order);
            (!materialized.any(|ty| matches!(ty, Type::Any(_) | Type::UntypedAlias(_))))
                .then_some(materialized)
        };
        if second
            .iter()
            .any(|p| materialize_for_coverage(p.as_type()).is_none())
        {
            return false;
        }
        self.compare_param_list(
            first,
            second,
            ParamListCheck::LiteralCalls,
            |me, got, want| {
                let Some(got) = materialize_for_coverage(got) else {
                    return Err(SubsetError::Other);
                };
                if got == *want {
                    return me.is_subset_eq(&got, want);
                }
                if want.any(|ty| matches!(ty, Type::UntypedAlias(_))) {
                    return Err(SubsetError::Other);
                }
                // Preserve the full ordinary dispatch for bounds, type-object unions and scalars.
                if !want.any(|ty| match ty {
                    Type::ClassType(cls) => me.type_order.is_protocol(cls.class_object()),
                    _ => false,
                }) {
                    return me.is_subset_eq(&got, want);
                }
                let got_members = got.into_unions();
                let want_members = want.clone().into_unions();
                all(got_members.iter(), |got| {
                    let got_vars = got.collect_maybe_placeholder_vars();
                    for (want, vars) in me.solver.partial_sort_by_vars(&want_members) {
                        let vars = got_vars.iter().copied().chain(vars).collect::<Vec<_>>();
                        if me
                            .with_snapshot(&vars, |me| {
                                let top_protocol = matches!(want, Type::ClassType(cls)
                                    if me.type_order.is_protocol(cls.class_object()));
                                if !top_protocol
                                    && want.any(|ty| {
                                        matches!(ty, Type::ClassType(cls)
                                        if me.type_order.is_protocol(cls.class_object()))
                                    })
                                {
                                    return Err(SubsetError::Other);
                                }
                                if let Type::ClassType(want_class) = want
                                    && me.type_order.is_protocol(want_class.class_object())
                                {
                                    // Bounds supply guarantees, not substitutions for rigid inputs.
                                    let contract = match got {
                                        Type::Quantified(q) => {
                                            match q.restriction(&me.type_order).into_owned() {
                                                Restriction::Bound(bound) => bound,
                                                _ => return Err(SubsetError::Other),
                                            }
                                        }
                                        _ => got.clone(),
                                    };
                                    for contract in contract.into_unions() {
                                        // Object defaults on representatives do not belong to
                                        // every protocol implementation or materialization of Any.
                                        let promised =
                                            match &contract {
                                                Type::ClassType(cls)
                                                    if cls.is(KnownClass::Object)
                                                        || me
                                                            .type_order
                                                            .is_protocol(cls.class_object()) =>
                                                {
                                                    Some(me.type_order.get_protocol_member_names(
                                                        cls.class_object(),
                                                    ))
                                                }
                                                Type::Callable(_) => {
                                                    Some(SmallSet::from_iter([dunder::CALL]))
                                                }
                                                Type::Materialization => Some(SmallSet::new()),
                                                Type::Quantified(_) | Type::UntypedAlias(_) => {
                                                    return Err(SubsetError::Other);
                                                }
                                                _ => None,
                                            };
                                        if let Some(promised) = promised
                                            && me
                                                .type_order
                                                .get_protocol_member_names(
                                                    want_class.class_object(),
                                                )
                                                .iter()
                                                .any(|name| {
                                                    ProtocolMetadata::is_required_member(name)
                                                        && !promised.contains(name)
                                                })
                                        {
                                            return Err(SubsetError::Other);
                                        }
                                    }
                                }
                                me.is_subset_eq(got, want)
                            })
                            .is_ok()
                        {
                            return Ok(());
                        }
                    }
                    Err(SubsetError::Other)
                })
            },
        )
        .is_ok()
    }
}
