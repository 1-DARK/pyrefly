/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use pyrefly_types::tuple::Tuple;
use pyrefly_types::type_alias::TypeAliasData;
use pyrefly_types::types::Type;

pub(crate) fn is_fixed_tuple_leaf(ty: &Type) -> bool {
    match ty {
        Type::ClassType(cls) => {
            cls.targs().is_empty() && !cls.targs().has_instance_specialization()
        }
        Type::None | Type::LiteralString(_) | Type::Literal(_) => true,
        _ => false,
    }
}

/// Mark only the borrowed boundaries; visiting a raw body never follows its edges.
pub(crate) fn mark_compact_tuple_refs(ty: &mut Type) {
    match ty {
        Type::UntypedAlias(data) => {
            if let TypeAliasData::Ref(r) = data.as_mut() {
                r.compact_tuple = true;
            }
        }
        Type::Type(inner) => mark_compact_tuple_refs(inner),
        Type::Tuple(Tuple::Concrete(members)) => {
            for member in members {
                mark_compact_tuple_refs(member);
            }
        }
        _ => {}
    }
}
