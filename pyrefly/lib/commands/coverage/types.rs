/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use pyrefly_python::ignore::Tool;
use pyrefly_types::function::PropertyRole;
use ruff_text_size::TextRange;
use serde::Serialize;

/// Slot-level annotation counts for a symbol.
///
/// A "slot" is a single annotation site: a function return type, a function
/// parameter, or a module-level variable. Each slot falls into exactly one of
/// three buckets: typed (concrete annotation with no `Any`), any (annotation
/// that resolves to or contains `Any`), or untyped (no annotation at all).
/// `n_typable` is always the sum of the other three.
#[derive(Debug, Serialize, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SlotCounts {
    /// Total number of annotation sites.
    pub(crate) n_typable: usize,
    /// Sites with a concrete annotation containing no `Any`.
    pub(crate) n_typed: usize,
    /// Sites annotated but whose resolved type contains `Any`.
    pub(crate) n_any: usize,
    /// Sites with no annotation at all.
    pub(crate) n_untyped: usize,
}

impl SlotCounts {
    pub(crate) fn merge(self, other: SlotCounts) -> SlotCounts {
        SlotCounts {
            n_typable: self.n_typable + other.n_typable,
            n_typed: self.n_typed + other.n_typed,
            n_any: self.n_any + other.n_any,
            n_untyped: self.n_untyped + other.n_untyped,
        }
    }

    pub(crate) fn typed() -> SlotCounts {
        SlotCounts {
            n_typable: 1,
            n_typed: 1,
            n_any: 0,
            n_untyped: 0,
        }
    }

    pub(crate) fn any() -> SlotCounts {
        SlotCounts {
            n_typable: 1,
            n_typed: 0,
            n_any: 1,
            n_untyped: 0,
        }
    }

    pub(crate) fn untyped() -> SlotCounts {
        SlotCounts {
            n_typable: 1,
            n_typed: 0,
            n_any: 0,
            n_untyped: 1,
        }
    }

    pub(crate) fn as_untyped(self) -> SlotCounts {
        SlotCounts {
            n_typable: self.n_typable,
            n_typed: 0,
            n_any: 0,
            n_untyped: self.n_typable,
        }
    }

    /// Coverage: (n_typed + n_any) / n_typable. Treats Any-annotated slots as covered.
    pub(crate) fn coverage(&self) -> f64 {
        if self.n_typable == 0 {
            100.0
        } else {
            ((self.n_typed + self.n_any) as f64 / self.n_typable as f64) * 100.0
        }
    }

    /// Strict coverage: n_typed / n_typable. Only concrete types count.
    pub(crate) fn strict_coverage(&self) -> f64 {
        if self.n_typable == 0 {
            100.0
        } else {
            (self.n_typed as f64 / self.n_typable as f64) * 100.0
        }
    }
}

/// Annotation quality for a single slot, ordered so that `max()` gives "best-wins" semantics across
/// overloads. `Skip` is the neutral element.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum SlotRank {
    Skip,
    Untyped,
    Any,
    Typed,
}

impl From<SlotRank> for SlotCounts {
    fn from(rank: SlotRank) -> Self {
        match rank {
            SlotRank::Typed => SlotCounts::typed(),
            SlotRank::Any => SlotCounts::any(),
            SlotRank::Untyped => SlotCounts::untyped(),
            SlotRank::Skip => SlotCounts::default(),
        }
    }
}

/// Parameter dedup key for overload merging.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum ParamKey {
    Positional(usize),
    Named(String),
    VarPositional,
    VarKeyword,
}

#[derive(Debug, Copy, Clone, Serialize, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Location {
    pub(crate) line: usize,
    pub(crate) column: usize,
}

/// Slot info for a single function parameter, as consumed by overload merging.
#[derive(Debug, Clone)]
pub(crate) struct Parameter {
    /// Overload merge key (`None` for self/cls and implicit params).
    pub(crate) merge_key: Option<ParamKey>,
    pub(crate) rank: SlotRank,
}

/// Renamed from `Suppression` to avoid collision with `pyrefly_python::ignore::Suppression`.
#[derive(Debug, Serialize)]
pub(crate) struct ReportSuppression {
    /// The suppression tool (e.g. pyrefly, mypy, pyre).
    pub(crate) kind: Tool,
    pub(crate) codes: Vec<String>,
    pub(crate) location: Location,
}

#[derive(Debug)]
pub(crate) struct Function {
    pub(crate) name: String,
    pub(crate) return_rank: SlotRank,
    pub(crate) parameters: Vec<Parameter>,
    /// Property role if this function is a property accessor, `None` otherwise.
    pub(crate) property_role: Option<PropertyRole>,
    /// Number of non-self/cls, non-implicit params (for symbol counting).
    pub(crate) n_params: usize,
    pub(crate) slots: SlotCounts,
    pub(crate) location: Location,
    /// Byte span of the symbol, for rendering diagnostics.
    pub(crate) range: TextRange,
}

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct ReportClass {
    pub(crate) name: String,
    pub(crate) location: Location,
}

#[derive(Debug)]
pub(crate) struct Variable {
    pub(crate) name: String,
    pub(crate) slots: SlotCounts,
    pub(crate) location: Location,
    /// Byte span of the symbol, for rendering diagnostics.
    pub(crate) range: TextRange,
}

/// Per-symbol report with kind discriminator matching typestats' model.
#[derive(Debug, Serialize)]
#[serde(tag = "kind")]
pub(crate) enum SymbolReport {
    #[serde(rename = "attr")]
    Attr {
        name: String,
        #[serde(flatten)]
        slots: SlotCounts,
        location: Location,
    },
    #[serde(rename = "function")]
    Function {
        name: String,
        #[serde(flatten)]
        slots: SlotCounts,
        #[serde(skip)]
        n_params: usize,
        location: Location,
    },
    #[serde(rename = "class")]
    Class {
        name: String,
        #[serde(flatten)]
        slots: SlotCounts,
        location: Location,
    },
    #[serde(rename = "property")]
    Property {
        name: String,
        #[serde(flatten)]
        slots: SlotCounts,
        location: Location,
    },
}

impl SymbolReport {
    pub(crate) fn name(&self) -> &str {
        match self {
            Self::Attr { name, .. }
            | Self::Function { name, .. }
            | Self::Class { name, .. }
            | Self::Property { name, .. } => name,
        }
    }

    pub(crate) fn name_mut(&mut self) -> &mut String {
        match self {
            Self::Attr { name, .. }
            | Self::Function { name, .. }
            | Self::Class { name, .. }
            | Self::Property { name, .. } => name,
        }
    }

    pub(crate) fn slots(&self) -> &SlotCounts {
        match self {
            Self::Attr { slots, .. }
            | Self::Function { slots, .. }
            | Self::Class { slots, .. }
            | Self::Property { slots, .. } => slots,
        }
    }
}

/// Per-kind counts of the symbols in a report.
#[derive(Debug, Serialize, Default, Clone, Copy)]
pub(crate) struct SymbolCounts {
    pub(crate) n_functions: usize,
    pub(crate) n_methods: usize,
    pub(crate) n_function_params: usize,
    pub(crate) n_method_params: usize,
    pub(crate) n_classes: usize,
    pub(crate) n_attrs: usize,
    pub(crate) n_properties: usize,
    pub(crate) n_type_ignores: usize,
}

impl SymbolCounts {
    pub(crate) fn merge(self, other: SymbolCounts) -> SymbolCounts {
        SymbolCounts {
            n_functions: self.n_functions + other.n_functions,
            n_methods: self.n_methods + other.n_methods,
            n_function_params: self.n_function_params + other.n_function_params,
            n_method_params: self.n_method_params + other.n_method_params,
            n_classes: self.n_classes + other.n_classes,
            n_attrs: self.n_attrs + other.n_attrs,
            n_properties: self.n_properties + other.n_properties,
            n_type_ignores: self.n_type_ignores + other.n_type_ignores,
        }
    }
}

#[derive(Debug, Serialize)]
pub(crate) struct ModuleReport {
    /// Fully-qualified module name (e.g. "mypackage.submodule").
    pub(crate) name: String,
    /// Filesystem path to the module source file.
    pub(crate) path: String,
    /// Names of symbols defined in this module.
    pub(crate) names: Vec<String>,
    pub(crate) line_count: usize,
    pub(crate) symbol_reports: Vec<SymbolReport>,
    pub(crate) type_ignores: Vec<ReportSuppression>,
    #[serde(flatten)]
    pub(crate) slots: SlotCounts,
    pub(crate) coverage: f64,
    pub(crate) strict_coverage: f64,
    #[serde(flatten)]
    pub(crate) symbols: SymbolCounts,
}

#[derive(Debug, Serialize)]
pub(crate) struct ReportSummary {
    pub(crate) n_modules: usize,
    #[serde(flatten)]
    pub(crate) slots: SlotCounts,
    pub(crate) coverage: f64,
    pub(crate) strict_coverage: f64,
    #[serde(flatten)]
    pub(crate) symbols: SymbolCounts,
}

#[derive(Debug, Serialize)]
pub(crate) struct FullReport {
    /// `"{major}.{minor}"` version for this report format.
    pub(crate) schema_version: String,
    pub(crate) module_reports: Vec<ModuleReport>,
    pub(crate) summary: ReportSummary,
}
