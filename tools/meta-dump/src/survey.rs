//! `meta-survey`: a histogram of the chunk tags of the CTSEMETA files of a folder or an install
//! (roadmap T11-003).
//!
//! Counted: the frame sections the reader reports, `DTTY` and `ADIM` blocks of the type table, and
//! the array markers inside the object data (`DCON`, `STAR`, `SSAR`, `DTRS`). The markers are
//! found by searching the object bytes, so a raw byte array that holds the same four letters is
//! counted too. Files that are not CTSEMETA are counted by their extension.

use std::collections::BTreeMap;

use ss2_meta::Container;

use crate::node::Node;

const MARKERS: [&[u8; 4]; 4] = [b"DCON", b"STAR", b"SSAR", b"DTRS"];

/// How often a tag occurs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Count {
    /// Files that have it.
    pub files: u64,
    /// Occurrences in all of them.
    pub count: u64,
}

/// The histogram.
#[derive(Debug, Default)]
pub struct Survey {
    /// CTSEMETA files read.
    pub files: u64,
    /// Tag to count.
    pub tags: BTreeMap<String, Count>,
    /// Files without a readable CTSEMETA frame, by extension.
    pub other: BTreeMap<String, u64>,
}

impl Survey {
    /// Count the file with extension `ext` and content `data`.
    pub fn add(&mut self, ext: &str, data: &[u8]) {
        let Ok(c) = Container::parse(data) else {
            *self.other.entry(ext.to_string()).or_default() += 1;
            return;
        };
        self.files += 1;
        let mut here: BTreeMap<String, u64> = BTreeMap::new();
        for s in &c.sections {
            *here
                .entry(String::from_utf8_lossy(&s.tag).into_owned())
                .or_default() += 1;
        }
        for (tag, n) in [("DTTY", c.types.len()), ("ADIM", c.array_dims.len())] {
            if n > 0 {
                here.insert(tag.to_string(), n as u64);
            }
        }
        if let Some(objects) = c.sections.iter().find(|s| &s.tag == b"OBJS") {
            for w in data[objects.range.clone()].windows(4) {
                if MARKERS.iter().any(|m| w == m.as_slice()) {
                    *here
                        .entry(String::from_utf8_lossy(w).into_owned())
                        .or_default() += 1;
                }
            }
        }
        for (tag, n) in here {
            let total = self.tags.entry(tag).or_default();
            total.files += 1;
            total.count += n;
        }
    }

    /// The histogram as a document for [`Node::to_json`].
    pub fn to_node(&self) -> Node {
        Node::map([
            ("files", Node::int(self.files)),
            (
                "tags",
                Node::List(
                    self.tags
                        .iter()
                        .map(|(tag, c)| {
                            Node::map([
                                ("tag", Node::str(tag)),
                                ("files", Node::int(c.files)),
                                ("count", Node::int(c.count)),
                            ])
                        })
                        .collect(),
                ),
            ),
            (
                "other",
                Node::List(
                    self.other
                        .iter()
                        .map(|(ext, n)| {
                            Node::map([("ext", Node::str(ext)), ("files", Node::int(*n))])
                        })
                        .collect(),
                ),
            ),
        ])
    }

    /// The histogram as text.
    pub fn to_text(&self) -> String {
        use std::fmt::Write as _;
        let mut out = format!("{} CTSEMETA files\n", self.files);
        let _ = writeln!(out, "{:<6} {:>7} {:>10}", "tag", "files", "count");
        for (tag, c) in &self.tags {
            let _ = writeln!(out, "{tag:<6} {:>7} {:>10}", c.files, c.count);
        }
        for (ext, n) in &self.other {
            let _ = writeln!(out, "not CTSEMETA: {n} .{ext}");
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ss2_testkit::fixtures::ctsemeta::MetaBuilder;

    #[test]
    fn tags_are_counted_per_file_and_in_all() {
        let data = MetaBuilder::sample().build().unwrap();
        let mut s = Survey::default();
        s.add("mdl", &data);
        s.add("mdl", &data);
        s.add("txt", b"plain");
        assert_eq!(s.files, 2);
        let types = Container::parse(&data).unwrap().types.len() as u64;
        assert_eq!(
            s.tags["DTTY"],
            Count {
                files: 2,
                count: 2 * types
            }
        );
        assert_eq!(s.tags["INFO"], Count { files: 2, count: 2 });
        assert_eq!(s.other["txt"], 1);
        assert!(s.to_node().to_json().contains("\"DTTY\""));
        assert!(s.to_text().contains("not CTSEMETA: 1 .txt"));
    }
}
