/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! Given a file, record which ignore statements are in it.
//!
//! Given `# type: ignore` we should ignore errors on that line.
//! Originally specified in <https://peps.python.org/pep-0484/>.
//!
//! You can also use the name of the linter, e.g. `# pyright: ignore`,
//! `# pyrefly: ignore`.
//!
//! You can specify a specific error code, e.g. `# pyrefly: ignore[bad-return]`.
//! Within a `# type: ignore[...]` comment, Pyrefly always treats codes prefixed
//! with `pyrefly:` selectively, e.g. `# type: ignore[pyrefly:bad-return]` only
//! suppresses `bad-return`. How other (unknown) codes are treated depends on the
//! `type-ignore-unknown-tag-behavior` config: by default (`suppress`) they blanket
//! suppress every Pyrefly diagnostic on the line, `downgrade-to-warning` caps
//! their severity at warning, and `no-effect` leaves Pyrefly diagnostics unchanged.
//! Note that Pyright will only honor such codes after `# pyright: ignore[code]`.
//!
//! You can also use `# mypy: ignore-errors`, `# pyrefly: ignore-errors`
//! or `# type: ignore` at the beginning of a file to suppress all errors.
//! `# pyrefly: ignore-errors[invalid-type]` suppresses only the listed error
//! codes across the file rather than all errors.
//!
//! For Pyre compatibility we also allow `# pyre-ignore` and `# pyre-fixme`
//! as equivalents to `pyre: ignore`, and `# pyre-ignore-all-errors` as
//! an equivalent to `type: ignore` on its own line.
//!
//! We are permissive with whitespace, allowing `#type:ignore[code]` and
//! `#  type:  ignore  [  code  ]`, but do not allow a space before the colon.

use std::ops::Range;

use clap::ValueEnum;
use dupe::Dupe;
use enum_iterator::Sequence;
use pyrefly_util::lined_buffer::LineNumber;
use pyrefly_util::lined_buffer::LinedBuffer;
use ruff_python_ast::Stmt;
use ruff_python_ast::token::TokenKind;
use ruff_python_ast::token::Tokens;
use ruff_python_parser::Mode;
use ruff_python_parser::lexer::lex;
use ruff_text_size::Ranged;
use ruff_text_size::TextRange;
use ruff_text_size::TextSize;
use serde::Deserialize;
use serde::Serialize;
use starlark_map::small_map::SmallMap;
use starlark_map::small_set::SmallSet;
use starlark_map::smallset;

use crate::docstring::Docstring;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Comment {
    range: TextRange,
    offset: usize,
}

#[derive(Debug, Clone, Copy)]
struct PhysicalLineRange {
    start: usize,
    content_end: usize,
    end: usize,
}

fn physical_line_ranges(code: &str) -> Vec<PhysicalLineRange> {
    let bytes = code.as_bytes();
    // Most sources end every line with a lone `\n`, which `str::find` locates with a vectorized
    // search. Only a source containing `\r` needs the byte-by-byte scan.
    let has_carriage_return = bytes.contains(&b'\r');
    let next_terminator = |from: usize| {
        let offset = if has_carriage_return {
            bytes[from..].iter().position(|&b| b == b'\r' || b == b'\n')
        } else {
            code[from..].find('\n')
        };
        offset.map(|offset| from + offset)
    };
    let mut lines = Vec::new();
    let mut line_start = 0;
    while let Some(content_end) = next_terminator(line_start) {
        let end = if bytes[content_end..].starts_with(b"\r\n") {
            content_end + 2
        } else {
            content_end + 1
        };
        lines.push(PhysicalLineRange {
            start: line_start,
            content_end,
            end,
        });
        line_start = end;
    }
    if line_start < code.len() {
        lines.push(PhysicalLineRange {
            start: line_start,
            content_end: code.len(),
            end: code.len(),
        });
    }
    lines
}

/// A module's physical lines, split using Python's universal-newline rules. Splitting walks
/// every byte of the source, so a module computes its lines once and shares them between the
/// passes that read the source line by line.
pub struct PhysicalLines<'a> {
    code: &'a str,
    ranges: Vec<PhysicalLineRange>,
}

impl<'a> PhysicalLines<'a> {
    pub fn new(code: &'a str) -> Self {
        Self {
            code,
            ranges: physical_line_ranges(code),
        }
    }

    /// The source the lines were split from.
    pub fn code(&self) -> &'a str {
        self.code
    }

    pub fn len(&self) -> usize {
        self.ranges.len()
    }

    pub fn is_empty(&self) -> bool {
        self.ranges.is_empty()
    }

    /// The text of the zero-indexed line `idx`, without its terminator.
    pub fn text(&self, idx: usize) -> &'a str {
        let line = self.ranges[idx];
        &self.code[line.start..line.content_end]
    }

    /// Whether the zero-indexed line `idx` starts at `offset`.
    fn line_starts_at(&self, idx: usize, offset: TextSize) -> bool {
        self.ranges[idx].start == offset.to_usize()
    }
}

/// A physical source line with its original line terminator.
#[derive(Debug, Clone, Copy)]
pub struct PhysicalLine<'a> {
    text: &'a str,
    ending: &'a str,
}

impl<'a> PhysicalLine<'a> {
    pub fn text(self) -> &'a str {
        self.text
    }

    pub fn ending(self) -> &'a str {
        self.ending
    }
}

/// Splits source using Python's universal-newline rules while retaining each
/// line's original terminator.
pub fn physical_lines_with_endings(code: &str) -> Vec<PhysicalLine<'_>> {
    physical_lines_iter(code).collect()
}

fn physical_lines_iter(code: &str) -> impl Iterator<Item = PhysicalLine<'_>> {
    physical_line_ranges(code)
        .into_iter()
        .map(move |line| PhysicalLine {
            text: &code[line.start..line.content_end],
            ending: &code[line.content_end..line.end],
        })
}

/// Records comment positions from their absolute source ranges.
fn comments_from_ranges(
    ranges: impl IntoIterator<Item = TextRange>,
    lines: &[PhysicalLineRange],
) -> SmallMap<LineNumber, Comment> {
    let mut comments = SmallMap::new();
    let mut line = 0;
    for range in ranges {
        let start = range.start().to_usize();
        while line + 1 < lines.len() && lines[line + 1].start <= start {
            line += 1;
        }
        let offset = start - lines[line].start;
        debug_assert!(offset <= lines[line].content_end - lines[line].start);
        let line_number = LineNumber::from_zero_indexed(line as u32);
        assert!(
            comments
                .insert(line_number, Comment { range, offset })
                .is_none(),
            "the Python lexer must emit at most one comment token per physical line"
        );
    }
    comments
}

/// Lexes comment positions without building a Python syntax tree.
fn comments_from_source(code: &str, lines: &[PhysicalLineRange]) -> SmallMap<LineNumber, Comment> {
    let mut lexer = lex(code, Mode::Module);
    comments_from_ranges(
        std::iter::from_fn(|| {
            loop {
                let kind = lexer.next_token();
                if kind.is_eof() {
                    return None;
                }
                if kind == TokenKind::Comment {
                    return Some(lexer.current_range());
                }
            }
        }),
        lines,
    )
}

/// Records comment positions from tokens produced by the canonical parse.
fn comments_from_tokens(
    tokens: &Tokens,
    lines: &[PhysicalLineRange],
) -> SmallMap<LineNumber, Comment> {
    comments_from_ranges(
        tokens
            .iter()
            .filter(|token| token.kind() == TokenKind::Comment)
            .map(|token| token.range()),
        lines,
    )
}

/// The name of the tool that is being suppressed.
/// Note that the variant names and docstrings are displayed in `pyrefly check --help`.
#[derive(PartialEq, Debug, Clone, Hash, Eq, Dupe, Copy, Sequence)]
#[derive(Deserialize, Serialize, ValueEnum)]
#[serde(rename_all = "kebab-case")]
pub enum Tool {
    /// Enables `# type: ignore`
    Type,
    /// Enables `# pyrefly: ignore` and `# pyrefly: ignore-errors`
    Pyrefly,
    /// Enables `# pyright: ignore`
    Pyright,
    /// Enables `# mypy: ignore-errors`
    Mypy,
    /// Enables `# ty: ignore`
    Ty,
    /// Enables `# pyre: ignore`, `# pyre-ignore`, `# pyre-fixme`, and `# pyre-ignore-all-errors`
    Pyre,
    /// Enables `# zuban: ignore`
    Zuban,
}

#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Deserialize,
    Serialize,
    ValueEnum,
    Default
)]
#[serde(rename_all = "kebab-case")]
pub enum TypeIgnoreUnknownTagBehavior {
    /// Unknown tags have no effect on Pyrefly diagnostics.
    NoEffect,
    /// Unknown tags cap Pyrefly diagnostics on the same line at warning severity.
    DowngradeToWarning,
    /// Unknown tags suppress all Pyrefly diagnostics on the line.
    #[default]
    Suppress,
}

/// The effect a suppression has on a diagnostic. The derived `Ord` ordering
/// (`None` < `DowngradeToWarning` < `Suppress`) encodes suppression precedence:
/// call sites combine the effects of multiple applicable suppressions with
/// `.max()` to pick the strongest one, so the variant order here is load-bearing
/// and must remain weakest-to-strongest.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum SuppressionEffect {
    None,
    DowngradeToWarning,
    Suppress,
}

impl Tool {
    /// The maximum length of any tool.
    const MAX_LEN: usize = 7;

    fn from_comment(x: &str) -> Option<Self> {
        match x {
            "type" => Some(Tool::Type),
            "pyrefly" => Some(Tool::Pyrefly),
            "pyre" => Some(Tool::Pyre),
            "pyright" => Some(Tool::Pyright),
            "mypy" => Some(Tool::Mypy),
            "ty" => Some(Tool::Ty),
            "zuban" => Some(Tool::Zuban),
            _ => None,
        }
    }

    pub fn default_enabled() -> SmallSet<Self> {
        smallset! { Self::Type, Self::Pyrefly }
    }

    pub fn all() -> SmallSet<Self> {
        enum_iterator::all::<Self>().collect()
    }
}

impl std::fmt::Display for Tool {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let value = self
            .to_possible_value()
            .expect("every Tool variant is a clap value");
        f.write_str(value.get_name())
    }
}

/// A simple lexer that deals with the rules around whitespace.
/// As it consumes the string, it will move forward.
struct Lexer<'a>(&'a str);

impl<'a> Lexer<'a> {
    /// The string starts with the given string, return `true` if so.
    fn starts_with(&mut self, x: &str) -> bool {
        match self.0.strip_prefix(x) {
            Some(x) => {
                self.0 = x;
                true
            }
            None => false,
        }
    }

    /// The string starts with `tool:`, return the tool if it does.
    fn starts_with_tool(&mut self) -> Option<Tool> {
        let p = self
            .0
            .as_bytes()
            .iter()
            .take(Tool::MAX_LEN + 1)
            .position(|&c| c == b':')?;
        let tool = Tool::from_comment(&self.0[..p])?;
        self.0 = &self.0[p + 1..];
        Some(tool)
    }

    /// Trim whitespace from the start of the string.
    /// Return `true` if the string was changed.
    fn trim_start(&mut self) -> bool {
        let before = self.0;
        self.0 = self.0.trim_start();
        self.0.len() != before.len()
    }

    /// Return `true` if the string is empty or only whitespace.
    fn blank(&mut self) -> bool {
        self.0.trim_start().is_empty()
    }

    /// Return `true` if the string is at the start of a word boundary.
    /// That means the next char is not something that continues an identifier.
    fn word_boundary(&mut self) -> bool {
        self.0
            .chars()
            .next()
            .is_none_or(|c| !c.is_alphanumeric() && c != '-' && c != '_')
    }

    /// Finish and return the rest of the string.
    fn rest(self) -> &'a str {
        self.0
    }
}

#[derive(PartialEq, Debug, Clone, Hash, Eq)]
pub struct Suppression {
    tool: Tool,
    /// The permissible error kinds, use empty Vec to mean any are allowed
    kind: Vec<String>,
    /// The line number where the suppression comment is located.
    /// This may differ from the line the suppression applies to
    /// (e.g., when the comment is on the line above).
    comment_line: LineNumber,
    /// Byte offset within `comment_line` of the `#` that starts the comment.
    comment_offset: usize,
    /// Byte offset within `comment_line` immediately after this suppression comment.
    /// This is either the next `#` on the line or the end of the line.
    comment_end_offset: usize,
}

/// A source edit that removes all or part of a suppression comment.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SuppressionEdit {
    /// The type checker targeted by the suppression.
    pub tool: Tool,
    /// The exact source range occupied by the suppression comment.
    pub range: TextRange,
    /// The source text expected in `range`, used to reject stale edits.
    pub expected: String,
    /// Replacement text for `range`; empty text removes the entire suppression.
    pub replacement: String,
}

/// Applies line-relative suppression edits in right-to-left order and cleans up the line.
pub fn apply_suppression_edits_to_line<'a>(
    line: &str,
    edits: impl IntoIterator<Item = (Range<usize>, &'a str)>,
) -> String {
    let mut updated = line.to_owned();
    let mut removed_whole_comment = false;
    for (range, replacement) in edits {
        updated.replace_range(range, replacement);
        removed_whole_comment |= replacement.is_empty();
    }
    if removed_whole_comment {
        updated.truncate(updated.trim_end().len());
    }
    if updated.trim().is_empty() {
        String::new()
    } else {
        updated
    }
}

impl Suppression {
    /// A blanket suppression for `tool` that matches every error code.
    fn blanket(
        tool: Tool,
        comment_line: LineNumber,
        comment_offset: usize,
        comment_end_offset: usize,
    ) -> Self {
        Self {
            tool,
            kind: Vec::new(),
            comment_line,
            comment_offset,
            comment_end_offset,
        }
    }

    /// Returns the line number where the suppression comment is located.
    pub fn comment_line(&self) -> LineNumber {
        self.comment_line
    }

    /// Returns the byte offset of the comment's `#` within `comment_line`.
    pub fn comment_offset(&self) -> usize {
        self.comment_offset
    }

    /// Returns the byte offset immediately after this suppression comment.
    pub fn comment_end_offset(&self) -> usize {
        self.comment_end_offset
    }

    /// Returns the error codes that this suppression applies to.
    /// An empty slice means the suppression applies to all error codes.
    pub fn error_codes(&self) -> &[String] {
        &self.kind
    }

    /// Returns the tool that this suppression is for.
    pub fn tool(&self) -> Tool {
        self.tool
    }

    fn effect(
        &self,
        kind: &str,
        type_ignore_unknown_tag_behavior: TypeIgnoreUnknownTagBehavior,
    ) -> SuppressionEffect {
        match self.tool {
            Tool::Pyrefly => {
                if self.kind.is_empty() || self.kind.iter().any(|x| x == kind) {
                    SuppressionEffect::Suppress
                } else {
                    SuppressionEffect::None
                }
            }
            Tool::Type => {
                if self.kind.is_empty()
                    || self
                        .kind
                        .iter()
                        .any(|x| x.strip_prefix("pyrefly:") == Some(kind))
                {
                    SuppressionEffect::Suppress
                } else if self.kind.iter().any(|x| !x.starts_with("pyrefly:")) {
                    match type_ignore_unknown_tag_behavior {
                        TypeIgnoreUnknownTagBehavior::NoEffect => SuppressionEffect::None,
                        TypeIgnoreUnknownTagBehavior::DowngradeToWarning => {
                            SuppressionEffect::DowngradeToWarning
                        }
                        TypeIgnoreUnknownTagBehavior::Suppress => SuppressionEffect::Suppress,
                    }
                } else {
                    SuppressionEffect::None
                }
            }
            _ => SuppressionEffect::Suppress,
        }
    }

    /// Build an edit that removes this suppression, or only `codes_to_remove` when present.
    pub fn removal_edit(
        &self,
        buffer: &LinedBuffer,
        codes_to_remove: Option<&SmallSet<String>>,
    ) -> SuppressionEdit {
        let line = buffer.content_in_line_range(self.comment_line, self.comment_line);
        let comment = line
            .get(self.comment_offset..self.comment_end_offset)
            .expect("suppression offsets must be within its source line");
        let replacement = codes_to_remove.map_or_else(String::new, |codes_to_remove| {
            let codes_start = comment
                .find('[')
                .expect("a code-specific suppression must contain an opening bracket")
                + 1;
            let codes_end = comment[codes_start..]
                .find(']')
                .map_or(comment.trim_end().len(), |offset| codes_start + offset);
            let codes = &comment[codes_start..codes_end];
            let separator = if codes.contains(", ") { ", " } else { "," };
            let kept = codes
                .split(',')
                .map(str::trim)
                .filter(|code| !code.is_empty() && !codes_to_remove.contains(*code))
                .collect::<Vec<_>>();
            assert!(
                !kept.is_empty(),
                "a partial suppression edit must retain at least one code"
            );
            format!(
                "{}{kept}{}",
                &comment[..codes_start],
                &comment[codes_end..],
                kept = kept.join(separator),
            )
        });
        let line_start = buffer.line_start(self.comment_line);
        SuppressionEdit {
            tool: self.tool,
            range: TextRange::new(
                line_start
                    + TextSize::try_from(self.comment_offset)
                        .expect("suppression offset must fit in u32"),
                line_start
                    + TextSize::try_from(self.comment_end_offset)
                        .expect("suppression offset must fit in u32"),
            ),
            expected: comment.to_owned(),
            replacement,
        }
    }
}

/// Malformed syntax in an ignore comment.
#[derive(PartialEq, Eq, Debug, Clone, Copy, Hash)]
pub enum MalformedReason {
    /// The directive keyword is not `ignore` (nor `ignore-errors`), e.g.
    /// `ignoree`, `ignored`, `ignore1`.
    UnknownDirective,
    /// A `[` opened an error-code list that was never closed, e.g. `ignore[no-such-code`.
    UnterminatedBracket,
    /// The error-code list is empty, e.g. `ignore[]` or `ignore[   ]`.
    EmptyBracket,
}

/// Syntax metadata independent of a comment's lenient suppression effects.
#[derive(PartialEq, Eq, Debug, Clone)]
pub struct MalformedIgnore {
    tool: Tool,
    range: TextRange,
    reason: MalformedReason,
}

impl MalformedIgnore {
    pub fn tool(&self) -> Tool {
        self.tool
    }

    pub fn reason(&self) -> MalformedReason {
        self.reason
    }

    /// The exact comment fragment, including its leading `#`.
    pub fn range(&self) -> TextRange {
        self.range
    }
}

/// Record the position of lines affected by ignore suppressions.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Ignore {
    /// The line number here represents the line that the suppression applies to,
    /// not the line of the suppression comment.
    ignores: SmallMap<LineNumber, Vec<Suppression>>,
    comments: SmallMap<LineNumber, Comment>,
    /// Comments that look like ignore directives but failed to parse. Used to
    /// emit `invalid-ignore-comment` diagnostics; does not affect suppression.
    malformed: Vec<MalformedIgnore>,
}

impl Ignore {
    pub fn new(code: &str) -> Self {
        let lines = PhysicalLines::new(code);
        let comments = comments_from_source(code, &lines.ranges);
        let (ignores, malformed) = Self::parse(&lines, &comments);
        Self {
            ignores,
            comments,
            malformed,
        }
    }

    /// Builds suppressions from parser tokens produced from the lines' source text.
    pub fn from_tokens(lines: &PhysicalLines, tokens: &Tokens) -> Self {
        let comments = comments_from_tokens(tokens, &lines.ranges);
        let (ignores, malformed) = Self::parse(lines, &comments);
        Self {
            ignores,
            comments,
            malformed,
        }
    }

    fn parse(
        lines: &PhysicalLines,
        comments: &SmallMap<LineNumber, Comment>,
    ) -> (SmallMap<LineNumber, Vec<Suppression>>, Vec<MalformedIgnore>) {
        let mut ignores: SmallMap<LineNumber, Vec<Suppression>> = SmallMap::new();
        let mut malformed: Vec<MalformedIgnore> = Vec::new();
        // If we see a comment on a non-code line, apply it to the next non-comment line.
        let mut pending = Vec::new();
        let mut line = LineNumber::default();
        for (idx, source_line) in lines.ranges.iter().enumerate() {
            let line_str = &lines.code[source_line.start..source_line.content_end];
            line = LineNumber::from_zero_indexed(idx as u32);
            let comment_start = comments.get(&line).map(|comment| comment.offset);
            let is_comment_only_line = comment_start
                .is_some_and(|comment_start| line_str[..comment_start].trim_start().is_empty());
            if !pending.is_empty() && (line_str.is_empty() || !is_comment_only_line) {
                ignores.entry(line).or_default().append(&mut pending);
            }
            let Some(comment_start) = comment_start else {
                continue;
            };
            // The lexer guarantees that comment_start points at the first hash.
            let comment = &line_str[comment_start..];
            let mut comment_starts = comment
                .match_indices('#')
                .map(|(offset, _)| offset)
                .peekable();
            while let Some(suppression_start) = comment_starts.next() {
                let suppression_end = comment_starts.peek().copied().unwrap_or(comment.len());
                let body = &comment[suppression_start + 1..suppression_end];
                let (supp, malformed_info) = Self::parse_ignore_comment(
                    body,
                    line,
                    comment_start + suppression_start,
                    comment_start + suppression_end,
                );
                if let Some((tool, reason)) = malformed_info {
                    malformed.push(MalformedIgnore {
                        tool,
                        range: TextRange::new(
                            TextSize::try_from(
                                source_line.start + comment_start + suppression_start,
                            )
                            .expect("comment offset fits in u32"),
                            TextSize::try_from(source_line.start + comment_start + suppression_end)
                                .expect("comment offset fits in u32"),
                        ),
                        reason,
                    });
                }
                if let Some(suppression) = supp {
                    if is_comment_only_line {
                        pending.push(suppression);
                    } else {
                        ignores.entry(line).or_default().push(suppression);
                    }
                }
            }
        }
        if !pending.is_empty() {
            ignores
                .entry(line.increment())
                .or_default()
                .append(&mut pending);
        }
        debug_assert!(
            malformed
                .windows(2)
                .all(|pair| pair[0].range.end() <= pair[1].range.start()),
            "malformed fragments must have ordered, non-overlapping source ranges"
        );
        (ignores, malformed)
    }

    /// Parse lenient suppression effects independently of malformed syntax.
    fn parse_ignore_comment(
        l: &str,
        comment_line: LineNumber,
        comment_offset: usize,
        comment_end_offset: usize,
    ) -> (Option<Suppression>, Option<(Tool, MalformedReason)>) {
        let mut lex = Lexer(l);
        lex.trim_start();
        let tool = if let Some(tool) = lex.starts_with_tool() {
            lex.trim_start();
            if !lex.starts_with("ignore") {
                return (None, None);
            }
            tool
        } else if lex.starts_with("pyre-ignore") || lex.starts_with("pyre-fixme") {
            Tool::Pyre
        } else {
            return (None, None);
        };

        let gap = lex.trim_start();
        let (kind, reason) = if lex.starts_with("[") {
            let rest = lex.rest();
            let (inside, closed) = rest
                .split_once(']')
                .map_or((rest, false), |(inside, _)| (inside, true));
            let kind = parse_error_codes(inside);
            let reason = if !closed {
                Some(MalformedReason::UnterminatedBracket)
            } else if kind.iter().all(String::is_empty) {
                Some(MalformedReason::EmptyBracket)
            } else {
                None
            };
            // An empty Type tag still applies the configured unknown-tag policy.
            (Some(kind), reason)
        } else if gap || lex.word_boundary() {
            (Some(Vec::new()), None)
        } else if tool == Tool::Type
            || (tool != Tool::Pyrefly && (lex.0.starts_with('-') || lex.0.starts_with('_')))
            || ((lex.starts_with("-errors") || lex.starts_with("-all-errors"))
                && lex.word_boundary())
        {
            // `# type: <identifier>` may be a type comment, not a misspelled directive.
            // File-level and other-tool directives are handled separately.
            return (None, None);
        } else {
            (None, Some(MalformedReason::UnknownDirective))
        };
        (
            kind.map(|kind| Suppression {
                tool,
                kind,
                comment_line,
                comment_offset,
                comment_end_offset,
            }),
            reason.map(|reason| (tool, reason)),
        )
    }

    /// Malformed comment fragments in source order, independent of suppression effects.
    pub fn malformed(&self) -> &[MalformedIgnore] {
        &self.malformed
    }

    pub fn suppression_effect(
        &self,
        start_line: LineNumber,
        kind: &str,
        enabled_ignores: &SmallSet<Tool>,
        type_ignore_unknown_tag_behavior: TypeIgnoreUnknownTagBehavior,
    ) -> SuppressionEffect {
        if let Some(suppressions) = self.ignores.get(&start_line)
            && let Some(effect) = suppressions
                .iter()
                .filter(|supp| enabled_ignores.contains(&supp.tool))
                .map(|supp| supp.effect(kind, type_ignore_unknown_tag_behavior))
                .max()
        {
            return effect;
        }
        SuppressionEffect::None
    }

    /// Whether a suppression that targets `suppression_line` fully suppresses the error.
    pub fn is_ignored_by_suppression_line(
        &self,
        suppression_line: LineNumber,
        start_line: LineNumber,
        end_line: LineNumber,
        kind: &str,
        enabled_ignores: &SmallSet<Tool>,
        type_ignore_unknown_tag_behavior: TypeIgnoreUnknownTagBehavior,
    ) -> bool {
        // If the error does not overlap the range, skip the more expensive check
        if start_line > suppression_line || end_line < suppression_line {
            return false;
        }
        let Some(suppressions) = self.ignores.get(&suppression_line) else {
            return false;
        };
        suppressions.iter().any(|supp| {
            enabled_ignores.contains(&supp.tool)
                && supp.effect(kind, type_ignore_unknown_tag_behavior)
                    == SuppressionEffect::Suppress
        })
    }

    // gets either just pyrefly ignores or pyrefly and type: ignore comments

    /// Returns an iterator over all suppressions in the file.
    /// Each item is a (line_number, suppressions) pair where line_number is where the suppression applies.
    pub fn iter(&self) -> impl Iterator<Item = (&LineNumber, &Vec<Suppression>)> {
        self.ignores.iter()
    }

    /// Gets the suppressions for a specific line.
    pub fn get(&self, line: &LineNumber) -> Option<&Vec<Suppression>> {
        self.ignores.get(line)
    }

    /// Returns the byte offset of the comment on a physical line.
    pub fn comment_start(&self, line: LineNumber) -> Option<usize> {
        self.comments.get(&line).map(|comment| comment.offset)
    }

    /// Returns the absolute source range of the comment on a physical line.
    pub fn comment_range(&self, line: LineNumber) -> Option<TextRange> {
        self.comments.get(&line).map(|comment| comment.range)
    }

    /// Returns all Python comment ranges in source order.
    pub fn comment_ranges(&self) -> impl Iterator<Item = TextRange> + '_ {
        self.comments.iter().map(|(_, comment)| comment.range)
    }

    /// Returns true if there are no suppressions.
    pub fn is_empty(&self) -> bool {
        self.ignores.is_empty()
    }
}

/// The start of the first statement of a module with statements `body` other than its docstring,
/// which ends the module's preamble: a directive for the whole file must come before it. `None`
/// if the module has no such statement, so that the whole file is its preamble.
pub fn preamble_end(body: &[Stmt]) -> Option<TextSize> {
    let docstring_len = usize::from(Docstring::range_from_stmts(body).is_some());
    body.get(docstring_len).map(|stmt| stmt.start())
}

/// The comments in `ignore` that are alone on their lines, with each one's line and the text of
/// that line.
fn own_line_comments<'a>(
    lines: &'a PhysicalLines,
    ignore: &'a Ignore,
) -> impl Iterator<Item = (LineNumber, Comment, &'a str)> + 'a {
    ignore.comments.iter().filter_map(|(line, comment)| {
        let text = lines.text(line.to_zero_indexed() as usize);
        text[..comment.offset]
            .trim()
            .is_empty()
            .then_some((*line, *comment, text))
    })
}

/// Parse top-level `ignore-errors` / `ignore-all-errors` / `type: ignore` directives.
///
/// Scans the comment-only lines of the preamble (see `preamble_end`) of the module with
/// statements `body` and comments `ignore`. Returns the file-level suppressions found; Pyrefly
/// entries may carry specific error codes (`# pyrefly: ignore-errors[code]`), while other tools
/// are blanket-only.
///
/// A bare `# type: ignore` is recognized only before the module's first statement, as the typing
/// spec requires, and only when another line follows it that doesn't start the first statement
/// after the docstring, since otherwise it could plausibly be meant as a per-line suppression.
pub fn parse_ignore_all(lines: &PhysicalLines, ignore: &Ignore, body: &[Stmt]) -> Vec<Suppression> {
    let preamble_end = preamble_end(body);
    let first_statement = body.first().map(|stmt| stmt.start());
    let mut res = Vec::new();
    for (line, comment, text) in own_line_comments(lines, ignore) {
        if preamble_end.is_some_and(|end| comment.range.start() >= end) {
            break;
        }
        let mut lex = Lexer(&text[comment.offset..]);
        if !lex.starts_with("#") {
            continue;
        }
        lex.trim_start();
        if lex.starts_with("pyre-ignore-all-errors") {
            res.push(Suppression::blanket(
                Tool::Pyre,
                line,
                comment.offset,
                text.len(),
            ));
        } else if let Some(tool) = lex.starts_with_tool() {
            lex.trim_start();
            if lex.0.starts_with("ignore-errors") {
                // Only Pyrefly honors specific codes; other tools are blanket-only.
                if let Some(kind) = parse_ignore_errors_body(&mut lex)
                    && (tool == Tool::Pyrefly || kind.is_empty())
                {
                    res.push(Suppression {
                        tool,
                        kind,
                        comment_line: line,
                        comment_offset: comment.offset,
                        comment_end_offset: text.len(),
                    });
                }
            } else if first_statement.is_none_or(|start| comment.range.start() < start)
                && let next = line.to_zero_indexed() as usize + 1
                && next < lines.len()
                && preamble_end.is_none_or(|end| !lines.line_starts_at(next, end))
                && lex.starts_with("ignore")
                && lex.blank()
            {
                res.push(Suppression::blanket(tool, line, comment.offset, text.len()));
            }
        }
    }
    res
}

/// Split the comma-separated error codes inside a `[...]` suppression into trimmed names.
fn parse_error_codes(inside: &str) -> Vec<String> {
    inside.split(',').map(|x| x.trim().to_owned()).collect()
}

/// Recognize an `ignore-errors` / `ignore-errors[code]` directive body, with the
/// leading `#` and `<tool>:` already consumed. Returns the error codes it names
/// (empty = blanket), or `None` if this is not an `ignore-errors` directive, its
/// `[` bracket is unclosed, or anything other than an explanatory `# …` comment
/// follows it.
fn parse_ignore_errors_body(lex: &mut Lexer) -> Option<Vec<String>> {
    if !lex.starts_with("ignore-errors") {
        return None;
    }
    lex.trim_start();
    let codes = if lex.starts_with("[") {
        // Drop empty entries so `[]`/trailing commas act as a blanket ignore
        // rather than a directive that matches nothing.
        let (inside, after) = lex.0.split_once(']')?;
        lex.0 = after;
        parse_error_codes(inside)
            .into_iter()
            .filter(|code| !code.is_empty())
            .collect()
    } else {
        Vec::new()
    };
    is_directive_end(lex.0).then_some(codes)
}

/// Whether `rest`, the text after a directive in its comment, ends the directive: it is blank, or
/// an explanatory `# …` comment.
fn is_directive_end(rest: &str) -> bool {
    let rest = rest.trim_start();
    rest.is_empty() || rest.starts_with('#')
}

/// Returns `true` if `comment` (a single `#…` comment, starting at its leading
/// `#`) is a pyrefly `ignore-errors` / `ignore-errors[code]` directive.
///
/// Shares directive recognition with `parse_ignore_all` via
/// `parse_ignore_errors_body`; the parsed codes are discarded since callers only
/// care whether the directive is present. Other tools and the line-level
/// `# pyrefly: ignore` form are intentionally excluded.
fn is_pyrefly_ignore_errors(comment: &str) -> bool {
    let Some(mut lex) = pyrefly_directive(comment) else {
        return false;
    };
    parse_ignore_errors_body(&mut lex).is_some()
}

/// Returns `true` if `comment` (a single `#…` comment, starting at its leading `#`)
/// is the `# pyrefly: partial` directive, which makes a shape-stub file patch the
/// module beneath it instead of replacing it.
pub fn is_partial_directive(comment: &str) -> bool {
    pyrefly_directive(comment)
        .is_some_and(|mut lex| lex.starts_with("partial") && is_directive_end(lex.0))
}

/// If `comment` (a single `#…` comment, starting at its leading `#`) is a pyrefly directive, the
/// rest of it after `# pyrefly:` and any following whitespace.
fn pyrefly_directive(comment: &str) -> Option<Lexer<'_>> {
    let mut lex = Lexer(comment);
    if !lex.starts_with("#") {
        return None;
    }
    lex.trim_start();
    if lex.starts_with_tool() != Some(Tool::Pyrefly) {
        return None;
    }
    lex.trim_start();
    Some(lex)
}

/// Find the lines of pyrefly `ignore-errors` directives on comment-only lines after the preamble
/// (see `preamble_end`) of the module with statements `body` and comments `ignore`, where a
/// file-level suppression is silently inert. `parse_ignore_all` honors the directives in the
/// preamble, so the two functions partition directives into "honored" and "misplaced".
pub fn misplaced_ignore_errors(
    lines: &PhysicalLines,
    ignore: &Ignore,
    body: &[Stmt],
) -> Vec<LineNumber> {
    let Some(preamble_end) = preamble_end(body) else {
        return Vec::new();
    };
    own_line_comments(lines, ignore)
        .filter(|(_, comment, text)| {
            comment.range.start() >= preamble_end
                && is_pyrefly_ignore_errors(&text[comment.offset..])
        })
        .map(|(line, _, _)| line)
        .collect()
}

#[cfg(test)]
mod tests {
    use enum_iterator::all;
    use pyrefly_util::prelude::SliceExt;
    use ruff_python_ast::PySourceType;

    use super::*;
    use crate::ast::Ast;

    /// The file-level suppressions in `code`.
    fn ignore_all(code: &str) -> Vec<Suppression> {
        let (module, _, _) = Ast::parse(code, PySourceType::Python);
        parse_ignore_all(&PhysicalLines::new(code), &Ignore::new(code), &module.body)
    }

    /// The lines of the misplaced `ignore-errors` directives in `code`.
    fn misplaced(code: &str) -> Vec<LineNumber> {
        let (module, _, _) = Ast::parse(code, PySourceType::Python);
        misplaced_ignore_errors(&PhysicalLines::new(code), &Ignore::new(code), &module.body)
    }

    #[test]
    fn test_tool_name_round_trip() {
        for tool in all::<Tool>() {
            assert_eq!(Tool::from_comment(&tool.to_string()), Some(tool));
        }
    }

    #[test]
    fn test_parse_ignores() {
        fn f(x: &str, expect: &[(Tool, u32)]) {
            assert_eq!(
                &Ignore::new(x)
                    .ignores
                    .into_iter()
                    .flat_map(|(line, xs)| xs.map(|x| (x.tool, line.get())))
                    .collect::<Vec<_>>(),
                expect,
                "{x:?}"
            );
        }

        f("stuff # type: ignore # and then stuff", &[(Tool::Type, 1)]);
        f("more # stuff # type: ignore", &[(Tool::Type, 1)]);
        f(" pyrefly: ignore", &[]);
        f("normal line", &[]);
        f(
            "code # pyright: ignore\n# pyre-fixme\nmore code",
            &[(Tool::Pyright, 1), (Tool::Pyre, 3)],
        );
        f(
            "# type: ignore\n# pyright: ignore\n# bad\n\ncode",
            &[(Tool::Type, 4), (Tool::Pyright, 4)],
        );

        // Ignore `# pyrefly: ignore` inside a string but not before/after
        f("x = 1 + '# pyrefly: ignore'", &[]);
        f("x = ''  # pyrefly: ignore", &[(Tool::Pyrefly, 1)]);
        f("x = '''# pyrefly: ignore'''", &[]);
        f(
            r#"
x = """
x = 1  # pyrefly: ignore
"""
        "#,
            &[],
        );
        f(
            r#"
import textwrap
textwrap.dedent("""\
x = 1  # pyrefly: ignore
""")
        "#,
            &[],
        );
        f(
            r#"
x = """  # pyrefly: ignore
"""
        "#,
            &[],
        );
        f(
            r#"
x = """
# pyrefly: ignore"""
        "#,
            &[],
        );
        f(
            r#"
x = """
"""  # pyrefly: ignore
        "#,
            &[(Tool::Pyrefly, 3)],
        );
        f("x = ''''''  # pyrefly: ignore", &[(Tool::Pyrefly, 1)]);
        // A triple-quoted expression inside an f-string must not leave the
        // following line looking like part of a multiline string.
        f(
            "x = f'start{\"\"\"message\n\"\"\"}end'\ny: int = \"hello\"  # pyrefly: ignore[bad-assignment]",
            &[(Tool::Pyrefly, 3)],
        );
        f(
            "x = fr'start{\"\"\"# pyrefly: ignore\n\"\"\"}end'\ny: int = \"hello\"  # pyrefly: ignore[bad-assignment]",
            &[(Tool::Pyrefly, 3)],
        );
        f(
            "x = f'start{\"\"\"message\r\n\"\"\"}end'\r\ny: int = \"hello\"  # pyrefly: ignore[bad-assignment]",
            &[(Tool::Pyrefly, 3)],
        );
        f(
            "x = t'start{\"\"\"message\n\"\"\"}end'\ny: int = \"hello\"  # pyrefly: ignore[bad-assignment]",
            &[(Tool::Pyrefly, 3)],
        );
        f(r##"x = f"{"# pyrefly: ignore"}""##, &[]);
        f(
            r##"y: int = f"{"a#b"}" # pyrefly: ignore[bad-assignment]"##,
            &[(Tool::Pyrefly, 1)],
        );
        f(
            "a = \"\"\"xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx\ryyy\"\"\" # comment\nb = f'{1}'  # pyrefly: ignore",
            &[(Tool::Pyrefly, 3)],
        );
    }

    #[test]
    fn test_suppression_comment_offset() {
        fn f(x: &str, expect: &[(u32, usize, usize)]) {
            assert_eq!(
                &Ignore::new(x)
                    .ignores
                    .into_iter()
                    .flat_map(|(_, xs)| {
                        xs.map(|x| (x.comment_line.get(), x.comment_offset, x.comment_end_offset))
                    })
                    .collect::<Vec<_>>(),
                expect,
                "{x:?}"
            );
        }

        f("x = 1  # type: ignore", &[(1, 7, 21)]);
        // Not the `#` inside the string literal
        f(r##"x: str = "#hash"  # type: ignore"##, &[(1, 18, 32)]);
        // Line starts inside a triple-quoted string that closes mid-line
        f("x = \"\"\"\n#fake\"\"\" # type: ignore", &[(2, 9, 23)]);
        // A comment above code keeps its own line and offset
        f("  # type: ignore\nx = 1", &[(1, 2, 16)]);
        // Co-located suppressions retain distinct, non-overlapping spans.
        f(
            "x = 1  # pyrefly: ignore  # type: ignore",
            &[(1, 7, 26), (1, 26, 40)],
        );
    }

    #[test]
    fn test_parse_ignore_comment() {
        let line = LineNumber::default();
        let suppression = |x: &str, tool, kind: &[&str]| Suppression {
            tool,
            kind: kind.iter().map(|x| (*x).to_owned()).collect(),
            comment_line: line,
            comment_offset: 0,
            comment_end_offset: x.len() + 1,
        };
        let valid = |x: &str, tool, kind: &[&str]| {
            assert_eq!(
                Ignore::parse_ignore_comment(x, line, 0, x.len() + 1),
                (Some(suppression(x, tool, kind)), None),
                "{x:?}"
            );
        };
        let not_directive = |x: &str| {
            assert_eq!(
                Ignore::parse_ignore_comment(x, line, 0, x.len() + 1),
                (None, None),
                "{x:?}"
            );
        };
        let malformed = |x: &str, tool, reason, supp_kind: Option<&[&str]>| {
            assert_eq!(
                Ignore::parse_ignore_comment(x, line, 0, x.len() + 1),
                (
                    supp_kind.map(|kind| suppression(x, tool, kind)),
                    Some((tool, reason))
                ),
                "{x:?}"
            );
        };

        not_directive("ignore: pyrefly");
        valid("pyrefly: ignore", Tool::Pyrefly, &[]);
        valid(
            "pyrefly: ignore[bad-return]",
            Tool::Pyrefly,
            &["bad-return"],
        );
        valid("pyrefly: ignore[bad-]", Tool::Pyrefly, &["bad-"]);

        // Check spacing
        valid(" type: ignore ", Tool::Type, &[]);
        valid("type:ignore", Tool::Type, &[]);
        not_directive("type :ignore");

        // Check extras
        // Mypy rejects that, Pyright accepts it
        valid("type: ignore because it is wrong", Tool::Type, &[]);
        valid("type: ignore?", Tool::Type, &[]);

        valid("pyright: ignore", Tool::Pyright, &[]);
        valid("pyright: ignore[something]", Tool::Pyright, &["something"]);

        valid("pyre-ignore", Tool::Pyre, &[]);
        valid("pyre-ignore[7]", Tool::Pyre, &["7"]);
        valid("pyre-fixme[7]", Tool::Pyre, &["7"]);
        valid(
            "pyre-fixme[61]: `x` may not be initialized here.",
            Tool::Pyre,
            &["61"],
        );
        valid("pyre-fixme: core type error", Tool::Pyre, &[]);

        valid("zuban: ignore", Tool::Zuban, &[]);
        valid("zuban: ignore[something]", Tool::Zuban, &["something"]);

        // (a) keyword typo: a directive that reaches the `ignore` stem but
        // continues with an identifier char. Suppresses nothing, as today.
        malformed(
            "pyrefly: ignoree",
            Tool::Pyrefly,
            MalformedReason::UnknownDirective,
            None,
        );
        malformed(
            "pyrefly: ignoree[asdfasdf]",
            Tool::Pyrefly,
            MalformedReason::UnknownDirective,
            None,
        );
        malformed(
            "pyrefly: ignored",
            Tool::Pyrefly,
            MalformedReason::UnknownDirective,
            None,
        );
        not_directive("type: ignore1");
        not_directive("type: ignore_none");
        malformed(
            "pyrefly: ignore_none",
            Tool::Pyrefly,
            MalformedReason::UnknownDirective,
            None,
        );

        // (b) unterminated bracket: keep the lenient parse so suppression is
        // unchanged, but flag the comment.
        malformed(
            "type: ignore[hello",
            Tool::Type,
            MalformedReason::UnterminatedBracket,
            Some(&["hello"]),
        );
        malformed(
            "type: ignore[hello, world",
            Tool::Type,
            MalformedReason::UnterminatedBracket,
            Some(&["hello", "world"]),
        );

        // Empty brackets retain their raw suppression entries and a separate lint.
        malformed(
            "pyrefly: ignore[]",
            Tool::Pyrefly,
            MalformedReason::EmptyBracket,
            Some(&[""]),
        );
        malformed(
            "pyrefly: ignore[   ]",
            Tool::Pyrefly,
            MalformedReason::EmptyBracket,
            Some(&[""]),
        );
        malformed(
            "pyrefly: ignore[,]",
            Tool::Pyrefly,
            MalformedReason::EmptyBracket,
            Some(&["", ""]),
        );
        malformed(
            "pyrefly: ignore[ , ]",
            Tool::Pyrefly,
            MalformedReason::EmptyBracket,
            Some(&["", ""]),
        );
        malformed(
            "type: ignore[]",
            Tool::Type,
            MalformedReason::EmptyBracket,
            Some(&[""]),
        );

        // A typo'd file-level directive (`ignore-errorss`) is still a typo.
        malformed(
            "pyrefly: ignore-errorss",
            Tool::Pyrefly,
            MalformedReason::UnknownDirective,
            None,
        );

        // Non-Pyrefly tools with hyphens or underscores are not typos.
        not_directive("mypy: ignore-missing-imports");

        // Real directives and non-directives are never flagged.
        not_directive("type: list[int]");
        not_directive("pyrefly: see ticket");
        not_directive("pyrefly: ignore-errors");
        not_directive("pyre-ignore-all-errors");
    }

    #[test]
    fn test_empty_entries_suppression_effects() {
        let line = LineNumber::default();
        for comment in [
            "type: ignore[]",
            "type: ignore[,]",
            "type: ignore[",
            "pyre-ignore[]",
        ] {
            let ignore = Ignore::new(&format!("x = 1  # {comment}"));
            for policy in [
                TypeIgnoreUnknownTagBehavior::Suppress,
                TypeIgnoreUnknownTagBehavior::DowngradeToWarning,
                TypeIgnoreUnknownTagBehavior::NoEffect,
            ] {
                assert_eq!(
                    ignore.suppression_effect(line, "bad-assignment", &Tool::all(), policy),
                    if comment.starts_with("pyre") {
                        SuppressionEffect::Suppress
                    } else {
                        match policy {
                            TypeIgnoreUnknownTagBehavior::Suppress => SuppressionEffect::Suppress,
                            TypeIgnoreUnknownTagBehavior::DowngradeToWarning => {
                                SuppressionEffect::DowngradeToWarning
                            }
                            TypeIgnoreUnknownTagBehavior::NoEffect => SuppressionEffect::None,
                        }
                    },
                    "{comment}: {policy:?}"
                );
            }
        }
        let ignore = Ignore::new("x = 1  # type: ignore[pyrefly:bad-return,]");
        assert_eq!(
            ignore.get(&line).unwrap()[0].error_codes(),
            &["pyrefly:bad-return", ""]
        );
        assert_eq!(
            ignore.suppression_effect(
                line,
                "bad-assignment",
                &Tool::all(),
                TypeIgnoreUnknownTagBehavior::DowngradeToWarning
            ),
            SuppressionEffect::DowngradeToWarning
        );
    }

    #[test]
    fn test_malformed_ignores_are_additive() {
        // A typo is recorded as malformed but suppresses nothing.
        let ig = Ignore::new("x = bad  # pyrefly: ignoree");
        assert_eq!(ig.malformed().len(), 1);
        assert_eq!(
            ig.malformed()[0].reason(),
            MalformedReason::UnknownDirective
        );
        assert!(ig.is_empty());

        // An unterminated bracket is flagged yet still suppresses, exactly as before.
        let ig = Ignore::new("x = bad  # pyrefly: ignore[no-such-code");
        assert_eq!(ig.malformed().len(), 1);
        assert_eq!(
            ig.malformed()[0].reason(),
            MalformedReason::UnterminatedBracket
        );
        assert!(!ig.is_empty());

        // A non-directive comment is never flagged.
        let ig = Ignore::new("y = list[int]  # type: list[int]");
        assert!(ig.malformed().is_empty());
    }

    #[test]
    fn test_type_ignore_specific_codes_require_pyrefly_prefix() {
        let enabled = Tool::default_enabled();
        let line = LineNumber::from_zero_indexed(0);
        let is_ignored = |ignore: &Ignore, kind| {
            ignore.suppression_effect(
                line,
                kind,
                &enabled,
                TypeIgnoreUnknownTagBehavior::default(),
            ) == SuppressionEffect::Suppress
        };

        let blanket = Ignore::new("x: int = ''  # type: ignore");
        assert!(is_ignored(&blanket, "bad-assignment"));

        let mypy_code = Ignore::new("x: int = ''  # type: ignore[assignment]");
        assert!(is_ignored(&mypy_code, "bad-assignment"));

        let pyrefly_code = Ignore::new("x: int = ''  # type: ignore[pyrefly:bad-assignment]");
        assert!(is_ignored(&pyrefly_code, "bad-assignment"));
        assert!(!is_ignored(&pyrefly_code, "bad-return"));

        let mixed_codes =
            Ignore::new("x: int = ''  # type: ignore[assignment, pyrefly:bad-assignment]");
        assert!(is_ignored(&mixed_codes, "bad-assignment"));

        assert_eq!(
            mypy_code.suppression_effect(
                line,
                "bad-assignment",
                &enabled,
                TypeIgnoreUnknownTagBehavior::DowngradeToWarning,
            ),
            SuppressionEffect::DowngradeToWarning
        );
        assert_eq!(
            mypy_code.suppression_effect(
                line,
                "bad-assignment",
                &enabled,
                TypeIgnoreUnknownTagBehavior::Suppress,
            ),
            SuppressionEffect::Suppress
        );

        let mismatched_pyrefly_code =
            Ignore::new("x: int = ''  # type: ignore[pyrefly:bad-return]");
        assert_eq!(
            mismatched_pyrefly_code.suppression_effect(
                line,
                "bad-assignment",
                &enabled,
                TypeIgnoreUnknownTagBehavior::Suppress,
            ),
            SuppressionEffect::None
        );

        let mixed_mismatched_codes =
            Ignore::new("x: int = ''  # type: ignore[assignment, pyrefly:bad-return]");
        assert_eq!(
            mixed_mismatched_codes.suppression_effect(
                line,
                "bad-assignment",
                &enabled,
                TypeIgnoreUnknownTagBehavior::Suppress,
            ),
            SuppressionEffect::Suppress
        );
    }

    #[test]
    fn test_preamble_end() {
        fn f(code: &str, expect: Option<u32>) {
            let (module, _, _) = Ast::parse(code, PySourceType::Python);
            assert_eq!(
                preamble_end(&module.body),
                expect.map(TextSize::new),
                "{code:?}"
            );
        }

        f("x = 5\n", Some(0));
        f("# comment\nx = 5\n", Some(10));
        // The docstring, in any quotes, belongs to the preamble.
        f("\"\"\"Doc.\"\"\"\nx = 5\n", Some(11));
        f("'Doc.'\nx = 5\n", Some(7));
        f("r\"\"\"Doc.\"\"\"\nx = 5\n", Some(12));
        // Only the first statement can be the docstring.
        f("\"Doc.\"\n\"More.\"\n", Some(7));
        // A module with only a docstring and comments is all preamble.
        f("\"Doc.\"\n# comment\n", None);
        f("", None);
    }

    #[test]
    fn test_parse_ignore_all() {
        fn f(x: &str, ignores: &[(Tool, u32, &[&str])]) {
            assert_eq!(
                ignore_all(x)
                    .into_iter()
                    .map(|x| (x.tool, x.comment_line.get(), x.kind))
                    .collect::<Vec<_>>(),
                ignores
                    .iter()
                    .map(|x| (x.0, x.1, x.2.iter().map(|x| (*x).to_owned()).collect()))
                    .collect::<Vec<_>>(),
                "{x:?}"
            );
        }

        f(
            "# pyrefly: ignore-errors\nx = 5",
            &[(Tool::Pyrefly, 1, &[])],
        );
        f(
            "# pyrefly: ignore-errors[bad-assignment]\nx = 5",
            &[(Tool::Pyrefly, 1, &["bad-assignment"])],
        );
        f(
            "# pyrefly: ignore-errors [ bad-assignment, bad-return ]\nx = 5",
            &[(Tool::Pyrefly, 1, &["bad-assignment", "bad-return"])],
        );
        // Empty brackets and trailing commas drop empty entries, acting as a blanket ignore.
        f(
            "# pyrefly: ignore-errors[]\nx = 5",
            &[(Tool::Pyrefly, 1, &[])],
        );
        f(
            "# pyrefly: ignore-errors[bad-assignment,]\nx = 5",
            &[(Tool::Pyrefly, 1, &["bad-assignment"])],
        );
        // A missing closing bracket is malformed and rejected, not silently accepted.
        f("# pyrefly: ignore-errors[bad-assignment\nx = 5", &[]);
        f(
            "# comment\n# pyrefly: ignore-errors\nx = 5",
            &[(Tool::Pyrefly, 2, &[])],
        );
        f(
            "#comment\n  # indent\n# pyrefly: ignore-errors\nx = 5",
            &[(Tool::Pyrefly, 3, &[])],
        );
        f("x = 5\n# pyrefly: ignore-errors", &[]);
        // Directives are only recognized in the preamble; once real code (including an
        // import) appears the scan stops, so a later typed directive is inert — whether
        // it trails code, trails an import, or is sandwiched between code lines.
        f("x = 5\n# pyrefly: ignore-errors[bad-assignment]", &[]);
        f(
            "import os\n# pyrefly: ignore-errors[bad-assignment]\nx = 5",
            &[],
        );
        f(
            "x = 5\n# pyrefly: ignore-errors[bad-assignment]\ny = 6",
            &[],
        );
        f("# type: ignore\n\nx = 5", &[(Tool::Type, 1, &[])]);
        f(
            "# comment\n# type: ignore\n# comment\nx = 5",
            &[(Tool::Type, 2, &[])],
        );
        f("# type: ignore\nx = 5", &[]);
        // With no line after it, `# type: ignore` is a per-line suppression.
        f("# type: ignore", &[]);
        f("# type: ignore\n", &[]);
        f("# pyre-ignore-all-errors\nx = 5", &[(Tool::Pyre, 1, &[])]);
        f(
            "# mypy: ignore-errors\n#pyrefly:ignore-errors",
            &[(Tool::Mypy, 1, &[]), (Tool::Pyrefly, 2, &[])],
        );
        f("# mypy: ignore-errors[bad-assignment]\nx = 5", &[]);
        f(
            "\r# pyrefly: ignore-errors\rx = 5",
            &[(Tool::Pyrefly, 2, &[])],
        );

        // Anything else on the line, other than space or an explanatory comment, makes it invalid.
        f("# pyrefly: ignore-errors because I want to\nx = 5", &[]);
        f(
            "# pyrefly: ignore-errors # because I want to\nx = 5",
            &[(Tool::Pyrefly, 1, &[])],
        );
        f(
            "# pyrefly: ignore-errors[bad-assignment] # because I want to\nx = 5",
            &[(Tool::Pyrefly, 1, &["bad-assignment"])],
        );
        f(
            "# pyrefly: ignore-errors \nx = 5",
            &[(Tool::Pyrefly, 1, &[])],
        );
    }

    #[test]
    fn test_parse_ignore_all_with_docstring() {
        fn f(x: &str, ignores: &[(Tool, u32, &[&str])]) {
            assert_eq!(
                ignore_all(x)
                    .into_iter()
                    .map(|x| (x.tool, x.comment_line.get(), x.kind))
                    .collect::<Vec<_>>(),
                ignores
                    .iter()
                    .map(|x| (x.0, x.1, x.2.iter().map(|x| (*x).to_owned()).collect()))
                    .collect::<Vec<_>>(),
                "{x:?}"
            );
        }

        // ignore-errors after a docstring should work
        f(
            "\"\"\"\nmodule docstring\n\"\"\"\n# pyrefly: ignore-errors\nx = 5",
            &[(Tool::Pyrefly, 4, &[])],
        );

        // typed ignore-errors[code] after a docstring should also work
        f(
            "\"\"\"\nmodule docstring\n\"\"\"\n# pyrefly: ignore-errors[bad-assignment]\nx = 5",
            &[(Tool::Pyrefly, 4, &["bad-assignment"])],
        );

        // bare `# type: ignore` after docstring should NOT be recognized
        f(
            "\"\"\"\nmodule docstring\n\"\"\"\n# type: ignore\n\nx = 5",
            &[],
        );

        // ignore-errors before a docstring should still work
        f(
            "# pyrefly: ignore-errors\n\"\"\"\nmodule docstring\n\"\"\"\nx = 5",
            &[(Tool::Pyrefly, 1, &[])],
        );
    }

    #[test]
    fn test_parse_ignore_all_with_other_preambles() {
        fn f(x: &str, ignores: &[(Tool, u32, &[&str])]) {
            assert_eq!(
                ignore_all(x)
                    .into_iter()
                    .map(|x| (x.tool, x.comment_line.get(), x.kind))
                    .collect::<Vec<_>>(),
                ignores
                    .iter()
                    .map(|x| (x.0, x.1, x.2.iter().map(|x| (*x).to_owned()).collect()))
                    .collect::<Vec<_>>(),
                "{x:?}"
            );
        }

        // A docstring in plain quotes or with a prefix is part of the preamble too.
        f(
            "\"Doc.\"\n# pyrefly: ignore-errors\nx = 5",
            &[(Tool::Pyrefly, 2, &[])],
        );
        f(
            "r\"\"\"Doc.\"\"\"\n# pyrefly: ignore-errors\nx = 5",
            &[(Tool::Pyrefly, 2, &[])],
        );
        // Only the first statement can be the docstring, so a second string ends the preamble.
        f("\"Doc.\"\n\"More.\"\n# pyrefly: ignore-errors\nx = 5", &[]);
        // A bare `# type: ignore` right before the docstring applies to the whole file.
        f(
            "# type: ignore\n\"\"\"Doc.\"\"\"\nx = 5",
            &[(Tool::Type, 1, &[])],
        );
    }

    #[test]
    fn test_misplaced_ignore_errors() {
        fn f(x: &str, expect: &[u32]) {
            assert_eq!(
                misplaced(x),
                expect
                    .iter()
                    .map(|line| LineNumber::new(*line).unwrap())
                    .collect::<Vec<_>>(),
                "{x:?}"
            );
        }

        // A directive after code, after an import, or sandwiched between code
        // lines is inert and therefore misplaced.
        f("x = 5\n# pyrefly: ignore-errors", &[2]);
        f("x = 5\n# pyrefly: ignore-errors[bad-assignment]", &[2]);
        f(
            "import os\n# pyrefly: ignore-errors[bad-assignment]\nx = 5",
            &[2],
        );
        f("x = 5\n# pyrefly: ignore-errors\ny = 6", &[2]);
        f("x = 5\r# pyrefly: ignore-errors", &[2]);
        // Multiple misplaced directives are all reported.
        f(
            "x = 5\n# pyrefly: ignore-errors\n# pyrefly: ignore-errors[bad-return]",
            &[2, 3],
        );
        // A trailing explanatory comment (or a test `# E:` marker) is tolerated.
        f("x = 5\n# pyrefly: ignore-errors  # E:", &[2]);
        f("x = 5\n# pyrefly: ignore-errors[bad-return]  # note", &[2]);

        // A directive in the preamble is honored by `parse_ignore_all`, so it is
        // never misplaced — whether it is the first line or follows comments.
        f("# pyrefly: ignore-errors\nx = 5", &[]);
        f("# comment\n# pyrefly: ignore-errors\nx = 5", &[]);
        f("# pyrefly: ignore-errors[bad-assignment]\nx = 5", &[]);

        // Other tools and the line-level form are not flagged.
        f("x = 5\n# mypy: ignore-errors", &[]);
        f("x = 5\n# pyre-ignore-all-errors", &[]);
        f("x = 5\n# pyrefly: ignore", &[]);
        f("x = 5\n# pyrefly: ignore[bad-return]", &[]);
        // Trailing prose (no `#`) is not a directive.
        f("x = 5\n# pyrefly: ignore-errors because I want to", &[]);
        // A same-line trailing directive is not on a comment-only line.
        f("x = 5  # pyrefly: ignore-errors", &[]);
    }

    #[test]
    fn test_is_partial_directive() {
        assert!(is_partial_directive("# pyrefly: partial"));
        assert!(is_partial_directive("#pyrefly:partial  "));
        assert!(!is_partial_directive("# pyrefly: partially"));
        assert!(is_partial_directive("# pyrefly: partial  # note"));
        assert!(!is_partial_directive("# type: partial"));
        assert!(!is_partial_directive("# pyrefly partial"));
    }

    #[test]
    fn test_misplaced_ignore_errors_with_docstring() {
        fn f(x: &str, expect: &[u32]) {
            assert_eq!(
                misplaced(x),
                expect
                    .iter()
                    .map(|line| LineNumber::new(*line).unwrap())
                    .collect::<Vec<_>>(),
                "{x:?}"
            );
        }

        // A directive after a docstring is still in the preamble: not misplaced.
        f(
            "\"\"\"\nmodule docstring\n\"\"\"\n# pyrefly: ignore-errors\nx = 5",
            &[],
        );
        // A directive after code that follows a docstring is misplaced.
        f(
            "\"\"\"\nmodule docstring\n\"\"\"\nx = 5\n# pyrefly: ignore-errors",
            &[5],
        );
        // A docstring in plain quotes is part of the preamble too.
        f("\"Doc.\"\n# pyrefly: ignore-errors\nx = 5", &[]);
        // Only the first statement can be the docstring, so a second string ends the preamble.
        f("\"Doc.\"\n\"More.\"\n# pyrefly: ignore-errors\nx = 5", &[3]);
        // A line inside a string is not a comment, even if it looks like a directive.
        f("x = \"\"\"\n# pyrefly: ignore-errors\n\"\"\"\n", &[]);
    }
}
