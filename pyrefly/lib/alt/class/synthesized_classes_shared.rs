/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use pyrefly_types::callable::Callable;
use pyrefly_types::callable::Param;
use pyrefly_types::callable::ParamList;
use pyrefly_types::class::Class;
use pyrefly_types::function::FuncMetadata;
use pyrefly_types::function::Function;
use pyrefly_types::types::Type;
use ruff_python_ast::name::Name;

use crate::alt::answers::LookupAnswer;
use crate::alt::answers_solver::AnswersSolver;

impl<'ctx, 'answer, Ans: LookupAnswer> AnswersSolver<'ctx, 'answer, Ans> {
    /// Wrap a parameter list and return type into a synthesized method `Type` bound to `cls`. Shared
    /// by the dataclass, attrs, and pydantic synthesizers, which all build methods this same way.
    pub(crate) fn synthesized_method(
        &self,
        cls: &Class,
        name: Name,
        params: Vec<Param>,
        ret: Type,
    ) -> Type {
        self.heap.mk_function(Function {
            signature: Callable::list(ParamList::new(params), ret),
            metadata: FuncMetadata::method(self, cls, name),
        })
    }
}
