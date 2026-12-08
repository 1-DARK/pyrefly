/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! Common utilities and helper functions for TSP request handling

use lsp_server::ErrorCode;
use lsp_server::Request;
use lsp_server::ResponseError;
use serde::Deserialize;
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::protocol as tsp;

// ---------------------------------------------------------------------------
// Backward compatibility shims (manually added)
// ---------------------------------------------------------------------------
// Provide the current protocol version.
// This references the generated TypeServerVersion::Current variant.
pub const TSP_PROTOCOL_VERSION: tsp::TypeServerVersion = tsp::TypeServerVersion::Current;

// -------------------------------------------------------------------------------------------------
// Compatibility shims for legacy handwritten code expecting older enum shapes / helper builders.
// These adapt the generated protocol.rs API (do NOT modify the generated file).
// Keep this section minimal; remove once all call sites are migrated.
// -------------------------------------------------------------------------------------------------

// Lightweight debug macro used by request handlers (avoids pulling in tracing for generated-ish code)
#[macro_export]
macro_rules! tsp_debug {
    ($($arg:tt)*) => {{
        if cfg!(debug_assertions) { eprintln!("[TSP] {}:", module_path!()); eprintln!($($arg)*); }
    }};
}
pub use tsp_debug;

/// Provide a Default implementation shim for ResolveImportOptions (all None)
impl Default for tsp::ResolveImportOptions {
    fn default() -> Self {
        // Historical default behavior used explicit false values. Tests assert these are Some(false)
        // to ensure stable wire format and avoid Option omission during serialization.
        tsp::ResolveImportOptions {
            allow_externally_hidden_access: Some(false),
            resolve_local_names: Some(false),
            skip_file_needed_check: Some(false),
        }
    }
}

/// Handle TypeServer Protocol (TSP) requests that don't implement the LSP Request trait
#[allow(dead_code)]
pub(crate) fn as_tsp_request<T>(
    x: &Request,
    method_name: &str,
) -> Option<Result<T, serde_json::Error>>
where
    T: DeserializeOwned,
{
    if x.method == method_name {
        match serde_json::from_value(x.params.clone()) {
            Ok(request) => Some(Ok(request)),
            Err(err) => Some(Err(err)),
        }
    } else {
        None
    }
}

/// Helper to build a JSON-RPC error response for TSP handlers
#[allow(dead_code)]
pub(crate) fn error_response(
    id: lsp_server::RequestId,
    code: i32,
    message: String,
) -> lsp_server::Response {
    lsp_server::Response {
        id,
        response_result: Err(ResponseError {
            code,
            message,
            data: None,
        }),
    }
}

// ---------------------------------------------------------------------------
// GetType request params (shared by getDeclaredType, getComputedType,
// getExpectedType)
// ---------------------------------------------------------------------------

/// The `arg` field in a getComputedType/getDeclaredType/getExpectedType request.
///
/// This can be either a `Node` (just `uri` + `range`) or a `Declaration`
/// (which contains a nested `node` with `uri` + `range`, plus extra fields).
/// We use `#[serde(untagged)]` so serde tries each variant in order.
#[derive(Serialize, Deserialize, PartialEq, Debug, Eq, Clone)]
#[serde(untagged)]
pub enum GetTypeArg {
    /// A Declaration with a nested `node` field containing the location.
    /// Must come first so serde tries the more-specific shape before the
    /// less-specific one.
    Declaration {
        node: GetTypeArgNode,
        #[serde(flatten)]
        _extra: serde_json::Value,
    },
    /// A simple Node with `uri` and `range`.
    Node(GetTypeArgNode),
}

/// The location fields shared by both Node and Declaration.node.
#[derive(Serialize, Deserialize, PartialEq, Debug, Eq, Clone)]
#[serde(rename_all = "camelCase")]
pub struct GetTypeArgNode {
    pub uri: String,
    pub range: tsp::Range,
}

impl GetTypeArg {
    /// Extract the URI from whichever variant we have.
    pub(crate) fn uri(&self) -> &str {
        match self {
            GetTypeArg::Declaration { node, .. } => &node.uri,
            GetTypeArg::Node(n) => &n.uri,
        }
    }

    /// Extract the start position of the range (used as the query position).
    pub(crate) fn position(&self) -> tsp::Position {
        match self {
            GetTypeArg::Declaration { node, .. } => node.range.start.clone(),
            GetTypeArg::Node(n) => n.range.start.clone(),
        }
    }

    /// Extract the end position of the range. Together with `position()` this
    /// recovers the full requested node range, which `getComputedType` uses to
    /// distinguish a whole call expression from its callee identifier.
    pub(crate) fn end_position(&self) -> tsp::Position {
        match self {
            GetTypeArg::Declaration { node, .. } => node.range.end.clone(),
            GetTypeArg::Node(n) => n.range.end.clone(),
        }
    }
}

/// Parameters for getComputedType, getDeclaredType, and getExpectedType
/// requests.
///
/// The client sends `{ "arg": Node | Declaration, "snapshot": number }`.
#[derive(Serialize, Deserialize, PartialEq, Debug, Eq, Clone)]
#[serde(rename_all = "camelCase")]
pub struct GetTypeParams {
    /// The node or declaration to query for type information.
    pub arg: GetTypeArg,

    /// Snapshot version — the server returns `ServerCancelled` when stale.
    pub snapshot: i32,
}

impl GetTypeParams {
    /// Convenience: extract the URI from the arg.
    pub fn uri(&self) -> &str {
        self.arg.uri()
    }

    /// Convenience: extract the start position from the arg's range.
    pub fn position(&self) -> tsp::Position {
        self.arg.position()
    }

    /// Convenience: extract the end position from the arg's range.
    pub fn end_position(&self) -> tsp::Position {
        self.arg.end_position()
    }
}

/// Creates a snapshot outdated error
#[allow(dead_code)]
pub fn snapshot_outdated_error() -> ResponseError {
    ResponseError {
        code: ErrorCode::ServerCancelled as i32,
        message: "Snapshot outdated".to_owned(),
        data: None,
    }
}

/// Creates a common error response for internal errors
#[allow(dead_code)]
fn create_internal_error(message: &str) -> ResponseError {
    ResponseError {
        code: ErrorCode::InternalError as i32,
        message: message.to_owned(),
        data: None,
    }
}

/// Creates a common error response for language services being disabled
#[allow(dead_code)]
fn language_services_disabled_error() -> ResponseError {
    ResponseError {
        code: ErrorCode::RequestFailed as i32,
        message: "Language services disabled".to_owned(),
        data: None,
    }
}
