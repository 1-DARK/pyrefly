/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! `pyrefly check --only-introduced-in`: report the errors of an earlier check that the
//! current check does not have.

use std::fs;
use std::io::BufWriter;
use std::io::Write;
use std::path::Path;

use anstream::stdout;
use anyhow::Context;
use anyhow::bail;
use clap::ValueEnum;
use pyrefly_config::config::BaselineFormat;
use pyrefly_config::config::BaselineMatchingMode;
use pyrefly_config::config::OutputFormat;
use pyrefly_config::error_kind::Severity;

use crate::error::baseline::BaselineProcessor;
use crate::error::baseline::prepare_baseline_rows;
use crate::error::error::ErrorRenderer;
use crate::error::error::ReportedError;
use crate::error::legacy::BaselineErrors;
use crate::error::legacy::LegacyErrors;

/// Read the `pyrefly check --output-format json` output at `path`, and return its errors
/// that `current` does not have, matched as `matching_mode` says. `current` holds the
/// current check's errors that no baseline suppressed, and the errors that a baseline
/// suppressed in the earlier check are left out too, so a baseline that both checks
/// apply cancels out.
fn introduced_errors(
    path: &Path,
    current: &[impl ReportedError + Copy],
    relative_to: &Path,
    matching_mode: BaselineMatchingMode,
    min_severity: Severity,
) -> anyhow::Result<LegacyErrors> {
    let earlier =
        fs::read_to_string(path).with_context(|| format!("while reading `{}`", path.display()))?;
    let earlier: LegacyErrors = serde_json::from_str(&earlier)
        .with_context(|| format!("`{}` is not valid JSON error output", path.display()))?;

    // Match against the current errors the way a baseline written by this check would.
    let mut rows: Vec<_> = current
        .iter()
        .filter(|e| e.severity() >= min_severity)
        .copied()
        .collect();
    prepare_baseline_rows(&mut rows, matching_mode);
    let processor = BaselineProcessor::from_baseline_errors(
        BaselineErrors::from_errors(relative_to, min_severity, &rows)
            .with_format(matching_mode, BaselineFormat::Full),
        relative_to,
        matching_mode,
    )?;

    let earlier = earlier
        .errors
        .into_iter()
        .filter(|error| !error.is_baselined())
        .collect();
    Ok(LegacyErrors {
        errors: processor
            .filter_legacy_errors(earlier, relative_to)?
            .into_iter()
            .filter(|error| error.severity() >= min_severity)
            .collect(),
    })
}

/// Print the errors of the earlier check at `path` that the current check does not have,
/// and return how many there are.
pub(crate) fn write_introduced_errors(
    path: &Path,
    current: &[impl ReportedError + Copy],
    relative_to: &Path,
    matching_mode: BaselineMatchingMode,
    min_severity: Severity,
    output_format: OutputFormat,
) -> anyhow::Result<usize> {
    let introduced = introduced_errors(path, current, relative_to, matching_mode, min_severity)?;
    let color_choice = stdout().current_choice();
    let mut writer = BufWriter::new(stdout().lock());
    match output_format {
        OutputFormat::Json => serde_json::to_writer_pretty(&mut writer, &introduced)?,
        // The earlier errors come from JSON, which has no source snippets, so text is always
        // written one line per error.
        OutputFormat::MinText | OutputFormat::FullText => {
            let mut renderer = ErrorRenderer::new(&mut writer, color_choice);
            for error in &introduced.errors {
                renderer.write_legacy(error)?;
            }
        }
        OutputFormat::OmitErrors => {}
        OutputFormat::FullTextWithGithub
        | OutputFormat::Github
        | OutputFormat::JunitXml
        | OutputFormat::CodeClimate
        | OutputFormat::Sarif => bail!(
            "`--only-introduced-in` does not support `--output-format {}`",
            output_format
                .to_possible_value()
                .expect("every output format has a name")
                .get_name()
        ),
    }
    writer.flush()?;
    Ok(introduced.errors.len())
}
