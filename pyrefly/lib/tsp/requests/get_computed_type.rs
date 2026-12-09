/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! Implementation of the `typeServer/getComputedType` TSP request.

use lsp_server::ResponseError;
use pyrefly_tsp_types::GetTypeParams;
use pyrefly_tsp_types::Type;
use pyrefly_util::telemetry::TelemetryEvent;

use crate::lsp::non_wasm::server::TspInterface;
use crate::state::transaction_manager::TransactionManager;
use crate::tsp::server::TspServer;

impl<T: TspInterface> TspServer<T> {
    /// Return the computed (inferred) type at the given position.
    ///
    /// The computed type reflects the type checker's analysis of the code
    /// flow — e.g. after narrowing inside an `isinstance` guard the computed
    /// type of a variable may be more specific than its declared annotation.
    pub(crate) fn handle_get_computed_type<'a>(
        &'a self,
        ide_transaction_manager: &mut TransactionManager<'a>,
        telemetry_event: &mut TelemetryEvent,
        params: GetTypeParams,
    ) -> Result<Option<Type>, ResponseError> {
        let start = params.position();
        let end = params.end_position();
        Ok(self.inner().computed_type_at_range(
            ide_transaction_manager,
            telemetry_event,
            params.uri(),
            start.line,
            start.character,
            end.line,
            end.character,
        ))
    }
}
