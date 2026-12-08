use std::collections::{BTreeMap, btree_map::Entry};
use std::fmt;

/// The stage encoded in a program label by its `VP` or `PP` field.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShaderStage {
    Vertex,
    Pixel,
}

/// The shape of a program's body, based on its first line of code.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProgramKind<'source> {
    /// A program starting with a version directive. Vertex headers may take fragments.
    Header { version: &'source str },
    /// A body without a leading version directive.
    Fragment,
    /// A label followed only by whitespace or comments.
    EmptyStub,
}

/// One named block in the supplied shader text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ShaderProgram<'source> {
    pub label: &'source str,
    pub family: &'source str,
    pub stage: ShaderStage,
    /// Model digits as written in the label, or an empty string for the base form.
    pub model_suffix: &'source str,
    pub variant: &'source str,
    pub kind: ProgramKind<'source>,
    /// One-based line number of the label.
    pub line: usize,
    /// Original body text through the next label or end of input.
    /// Label lines are omitted except where needed to preserve a multiline comment.
    pub body: &'source str,
}

/// A structural error while indexing the supplied shader text.
#[derive(Debug, PartialEq, Eq)]
pub enum ShaderLibraryError {
    MalformedLabel {
        line: usize,
    },
    DuplicateLabel {
        label: String,
        first_line: usize,
        line: usize,
    },
    UnclosedBlockComment {
        line: usize,
    },
}

impl fmt::Display for ShaderLibraryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MalformedLabel { line } => write!(f, "malformed shader label at line {line}"),
            Self::DuplicateLabel {
                label,
                first_line,
                line,
            } => write!(
                f,
                "duplicate shader label {label} at line {line} (first defined at line {first_line})"
            ),
            Self::UnclosedBlockComment { line } => {
                write!(f, "unclosed shader block comment starting at line {line}")
            }
        }
    }
}

impl std::error::Error for ShaderLibraryError {}

/// An index into the caller's `GPU-Programs.asm` text.
#[derive(Debug)]
pub struct ShaderLibrary<'source> {
    programs: Vec<ShaderProgram<'source>>,
    by_label: BTreeMap<&'source str, usize>,
}

impl<'source> ShaderLibrary<'source> {
    /// Indexes named program blocks and identifies leading version directives.
    ///
    /// Both comment styles are skipped when deciding where blocks start and whether
    /// they contain code. Instruction text and terminators are left to the assembler.
    pub fn parse(source: &'source str) -> Result<Self, ShaderLibraryError> {
        let source = source.strip_prefix('\u{feff}').unwrap_or(source);
        let mut library = Self {
            programs: Vec::new(),
            by_label: BTreeMap::new(),
        };
        let mut offset = 0;
        let mut body_start = 0;
        let mut block_comment = None;

        for (index, line) in source.split_inclusive('\n').enumerate() {
            let line_number = index + 1;
            let line_start = offset;
            offset += line.len();
            let started_in_comment = block_comment.is_some();
            let code = code_on_line(line, line_number, &mut block_comment);
            let Some((first, first_offset)) = code.first_part else {
                continue;
            };

            let mut label = None;
            if let Some((candidate, trailing)) = first.split_once(':') {
                let program = parse_label(candidate, line_number);
                let stands_alone = trailing.trim().is_empty() && !code.has_more_parts;
                match (program, stands_alone) {
                    (Some(program), true) => label = Some(program),
                    (None, true) | (Some(_), false) => {
                        return Err(ShaderLibraryError::MalformedLabel { line: line_number });
                    }
                    // Some instructions have their own inline prefix ending in a colon.
                    (None, false) => {}
                }
            }

            if let Some(program) = label {
                match library.by_label.entry(program.label) {
                    Entry::Occupied(entry) => {
                        return Err(ShaderLibraryError::DuplicateLabel {
                            label: program.label.to_owned(),
                            first_line: library.programs[*entry.get()].line,
                            line: line_number,
                        });
                    }
                    Entry::Vacant(entry) => {
                        entry.insert(library.programs.len());
                    }
                }
                if let Some(previous) = library.programs.last_mut() {
                    let body_end = if started_in_comment {
                        line_start + first_offset
                    } else {
                        line_start
                    };
                    previous.body = &source[body_start..body_end];
                }
                library.programs.push(program);
                body_start = if block_comment.is_some() {
                    line_start + first_offset + first.len()
                } else {
                    offset
                };
            } else if let Some(program) = library.programs.last_mut()
                && program.kind == ProgramKind::EmptyStub
            {
                program.kind = if !code.has_more_parts && is_version(first) {
                    ProgramKind::Header { version: first }
                } else {
                    ProgramKind::Fragment
                };
            }
        }

        if let Some(line) = block_comment {
            return Err(ShaderLibraryError::UnclosedBlockComment { line });
        }
        if let Some(previous) = library.programs.last_mut() {
            previous.body = &source[body_start..];
        }
        Ok(library)
    }

    /// All named blocks in file order.
    pub fn programs(&self) -> &[ShaderProgram<'source>] {
        &self.programs
    }

    /// Looks up the complete, case-sensitive program label without the colon.
    pub fn get(&self, label: &str) -> Option<&ShaderProgram<'source>> {
        self.by_label.get(label).map(|&index| &self.programs[index])
    }

    /// Finds all blocks of the requested family and stage in file order.
    pub fn family_programs<'library>(
        &'library self,
        family: &'library str,
        stage: ShaderStage,
    ) -> impl Iterator<Item = &'library ShaderProgram<'source>> {
        self.programs
            .iter()
            .filter(move |program| program.stage == stage && program.family == family)
    }
}

fn parse_label(label: &str, line: usize) -> Option<ShaderProgram<'_>> {
    let (first, rest) = label.as_bytes().split_first()?;
    if !(first.is_ascii_alphabetic() || *first == b'_')
        || !rest
            .iter()
            .all(|byte| byte.is_ascii_alphanumeric() || *byte == b'_')
    {
        return None;
    }

    label.match_indices('_').find_map(|(boundary, _)| {
        let family = &label[..boundary];
        let (stage_and_model, variant) = label[boundary + 1..].split_once('_')?;
        let (stage, model_suffix) = if let Some(suffix) = stage_and_model.strip_prefix("VP") {
            (ShaderStage::Vertex, suffix)
        } else {
            (ShaderStage::Pixel, stage_and_model.strip_prefix("PP")?)
        };
        if family.is_empty()
            || variant.is_empty()
            || !matches!(model_suffix, "" | "1" | "2" | "11" | "14" | "20")
        {
            return None;
        }

        Some(ShaderProgram {
            label,
            family,
            stage,
            model_suffix,
            variant,
            kind: ProgramKind::EmptyStub,
            line,
            body: "",
        })
    })
}

fn is_version(text: &str) -> bool {
    let text = text.strip_prefix("CT").unwrap_or(text);
    matches!(
        text.as_bytes(),
        [b'v' | b'p', b's', b'.', b'0'..=b'9', b'.', b'0'..=b'9']
    )
}

#[derive(Default)]
struct LineCode<'source> {
    first_part: Option<(&'source str, usize)>,
    has_more_parts: bool,
}

fn code_on_line<'source>(
    source_line: &'source str,
    line_number: usize,
    block_comment: &mut Option<usize>,
) -> LineCode<'source> {
    let mut code = LineCode::default();
    let mut remaining = source_line;
    loop {
        if block_comment.is_some() {
            let Some((_, after_comment)) = remaining.split_once("*/") else {
                break;
            };
            *block_comment = None;
            remaining = after_comment;
        }

        let comment = remaining
            .match_indices('/')
            .find(|(index, _)| matches!(remaining.as_bytes().get(index + 1), Some(b'/' | b'*')))
            .map(|(index, _)| index);
        let before_comment = &remaining[..comment.unwrap_or(remaining.len())];
        let start = before_comment.trim_start();
        let text = start.trim_end();
        if !text.is_empty() {
            if code.first_part.is_some() {
                code.has_more_parts = true;
            } else {
                let offset =
                    source_line.len() - remaining.len() + before_comment.len() - start.len();
                code.first_part = Some((text, offset));
            }
        }

        match comment {
            Some(start) if remaining[start..].starts_with("/*") => {
                *block_comment = Some(line_number);
                remaining = &remaining[start + 2..];
            }
            _ => break,
        }
    }
    code
}
