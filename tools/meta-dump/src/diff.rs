//! `meta-diff`: which bytes are the same in several files of one type and which vary
//! (roadmap T11-003).
//!
//! CTSEMETA files are compared section by section, offsets counted from the section's start, so
//! that a longer string table does not shift everything after it. Other files are compared as one
//! `file` section. Only the bytes every file has are compared; the lengths are printed.

use std::ops::Range;

use ss2_meta::Container;

use crate::node::Node;

/// One section as it lies in each file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SectionDiff {
    /// The section tag, or `file`.
    pub tag: String,
    /// The section's length in each file.
    pub lengths: Vec<usize>,
    /// Bytes compared: the shortest length.
    pub common: usize,
    /// The ranges, from the section's start, where the files are not all the same.
    pub variable: Vec<Range<usize>>,
}

impl SectionDiff {
    /// Number of compared bytes that differ.
    pub fn variable_bytes(&self) -> usize {
        self.variable.iter().map(ExactSizeIterator::len).sum()
    }
}

fn sections(data: &[u8]) -> Vec<(String, &[u8])> {
    match Container::parse(data) {
        Ok(c) => c
            .sections
            .iter()
            .map(|s| {
                (
                    String::from_utf8_lossy(&s.tag).into_owned(),
                    &data[s.range.clone()],
                )
            })
            .collect(),
        Err(_) => vec![("file".to_string(), data)],
    }
}

fn variable(parts: &[&[u8]], common: usize) -> Vec<Range<usize>> {
    let mut out: Vec<Range<usize>> = Vec::new();
    for i in 0..common {
        if parts.iter().all(|p| p[i] == parts[0][i]) {
            continue;
        }
        match out.last_mut() {
            Some(last) if last.end == i => last.end = i + 1,
            _ => out.push(i..i + 1),
        }
    }
    out
}

/// Compare `files`. A section is reported if every file has it.
pub fn diff(files: &[&[u8]]) -> Vec<SectionDiff> {
    let split: Vec<_> = files.iter().map(|f| sections(f)).collect();
    let Some(first) = split.first() else {
        return Vec::new();
    };
    first
        .iter()
        .filter_map(|(tag, _)| {
            let parts: Vec<&[u8]> = split
                .iter()
                .map(|s| s.iter().find(|(t, _)| t == tag).map(|(_, b)| *b))
                .collect::<Option<_>>()?;
            let common = parts.iter().map(|p| p.len()).min()?;
            Some(SectionDiff {
                tag: tag.clone(),
                lengths: parts.iter().map(|p| p.len()).collect(),
                common,
                variable: variable(&parts, common),
            })
        })
        .collect()
}

/// The result as a document for [`Node::to_json`].
pub fn to_node(names: &[String], result: &[SectionDiff]) -> Node {
    let int = |n: usize| Node::int(n as u64);
    Node::map([
        ("files", Node::List(names.iter().map(Node::str).collect())),
        (
            "sections",
            Node::List(
                result
                    .iter()
                    .map(|s| {
                        Node::map([
                            ("tag", Node::str(&s.tag)),
                            (
                                "lengths",
                                Node::List(s.lengths.iter().map(|&n| int(n)).collect()),
                            ),
                            ("common", int(s.common)),
                            ("variable_bytes", int(s.variable_bytes())),
                            (
                                "variable",
                                Node::List(
                                    s.variable
                                        .iter()
                                        .map(|r| Node::List(vec![int(r.start), int(r.end)]))
                                        .collect(),
                                ),
                            ),
                        ])
                    })
                    .collect(),
            ),
        ),
    ])
}

/// The result as text, with at most `runs` variable ranges for each section.
pub fn to_text(names: &[String], result: &[SectionDiff], runs: usize) -> String {
    use std::fmt::Write as _;
    let mut out = String::new();
    for (i, n) in names.iter().enumerate() {
        let _ = writeln!(out, "file {i}: {n}");
    }
    for s in result {
        let _ = writeln!(
            out,
            "{}: lengths {:?}, {} of {} common bytes vary",
            s.tag,
            s.lengths,
            s.variable_bytes(),
            s.common
        );
        for r in s.variable.iter().take(runs) {
            let _ = writeln!(out, "  +{:#x}..+{:#x} ({} bytes)", r.start, r.end, r.len());
        }
        if s.variable.len() > runs {
            let _ = writeln!(out, "  and {} more ranges", s.variable.len() - runs);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_files_give_the_variable_runs_of_the_common_part() {
        let got = diff(&[b"abcdefgh", b"abXXefYh", b"abcdefg"]);
        assert_eq!(got.len(), 1);
        assert_eq!((got[0].tag.as_str(), got[0].common), ("file", 7));
        assert_eq!(got[0].variable, [2..4, 6..7]);
        assert_eq!(got[0].variable_bytes(), 3);
        let text = to_text(&["a".into(), "b".into(), "c".into()], &got, 1);
        assert!(
            text.contains("3 of 7") && text.contains("and 1 more"),
            "{text}"
        );
    }

    #[test]
    fn a_container_is_compared_section_by_section() {
        use ss2_testkit::fixtures::ctsemeta::MetaBuilder;
        let mut a = MetaBuilder::new();
        a.identifier("one");
        let mut b = MetaBuilder::new();
        b.identifier("another name");
        let (a, b) = (a.build().unwrap(), b.build().unwrap());
        let got = diff(&[&a, &b]);
        let find = |tag: &str| got.iter().find(|s| s.tag == tag).unwrap();
        assert!(!find("IDNT").variable.is_empty());
        assert!(find("INTY").variable.is_empty(), "offsets are per section");
        assert!(to_node(&["a".into()], &got).to_json().contains("\"IDNT\""));
    }
}
