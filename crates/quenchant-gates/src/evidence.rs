//! The specification dependency graph: which specification clause names which
//! item.
//!
//! Two sources feed the graph, and both name items by definition path:
//!
//! - The policy library's records, written when its Dylint configuration names
//!   an `evidence_directory`: an `item` record for every function, constant,
//!   static, type, trait, variant and field (path, file, start position, line
//!   extent, documentation lines, revision) and a `clause` record for every
//!   executable clause, listing the items the compiler resolved inside it.
//! - Rustdoc's JSON output, whose `links` table maps each written intra-doc
//!   link of an item to the item rustdoc resolved. The gate parses the item's
//!   documentation itself, with the Markdown parser rustdoc runs, to learn
//!   which clause each link sits in.
//!
//! A rustdoc item is joined to its record by file, line and column, the start
//! position both tools report for the same definition. A link target in the
//! same crate is joined the same way; a target in another crate is joined by
//! the path rustdoc's `paths` table gives, or, when that table has no entry
//! (an associated item or a variant of a foreign type), by the written link
//! matched against the end of every indexed path. Where the join is ambiguous
//! every candidate is kept: a spurious obligation costs a re-read, a missed
//! one costs the evidence.
//!
//! # Boundaries
//!
//! Only clauses carry obligations. A link counts when it sits in a bullet of
//! the `# Specification` section, keyed by the bullet's lead word
//! (`requires`, `ensures`, …), or anywhere in an `# Errors`, `# Panics`,
//! `# Safety` or `# Termination` section, keyed by the section. The summary,
//! the `# Adequacy` section and examples name things without stating a claim
//! about them.

use alloc::collections::BTreeMap;
use alloc::collections::BTreeSet;
use core::num::NonZero;
use core::sync::atomic::AtomicUsize;
use core::sync::atomic::Ordering;
use std::collections::HashMap;
use std::path::Path;
use std::path::PathBuf;

use anodized::spec;
use pulldown_cmark::BrokenLink;
use pulldown_cmark::CowStr;
use pulldown_cmark::Event;
use pulldown_cmark::Options;
use pulldown_cmark::Parser;
use pulldown_cmark::Tag;
use pulldown_cmark::TagEnd;
use quenchant_shape::shape::Maybe;

use crate::GateError;
use crate::semantic::ColumnNumber;
use crate::semantic::Contains;
use crate::semantic::DocText;
use crate::semantic::ErrorMessage;
use crate::semantic::FileExtension;
use crate::semantic::ItemPath;
use crate::semantic::LineNumber;
use crate::semantic::SourceText;

quenchant_shape::reason_enum! {
    /// An item can carry no documentation.
    pub mod documentation {
        /// Why an item has no documentation lines.
        #[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
        pub enum Undocumented {
            /// The item carries no doc attribute.
            NoDocumentation,
        }
    }
}

quenchant_shape::reason_enum! {
    /// A position can be missing or name no indexed item.
    pub mod position {
        /// Why no item is found at a position.
        #[derive(Clone, Copy, Debug, Eq, PartialEq)]
        pub enum Unindexed {
            /// The rustdoc entry carries no source span.
            NoSpan,
            /// No item record starts at the position.
            NoItem,
        }
    }
}

quenchant_shape::reason_enum! {
    /// A documentation reader can be outside every heading and clause.
    mod reading {
        /// Why no heading text or clause is being read.
        #[derive(Clone, Copy, Debug, Eq, PartialEq)]
        pub enum Outside {
            /// The reader is between headings or clauses.
            Outside,
        }
    }
}

/// An inclusive range of source lines.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct LineSpan
{
    /// The first line, counted from one.
    pub first: LineNumber,
    /// The last line, at or after `first`.
    pub last: LineNumber,
}

impl LineSpan
{
    /// Whether `line` lies in the span.
    ///
    /// # Specification
    /// trivial.
    #[inline]
    #[must_use]
    pub fn contains(
        self,
        line: LineNumber,
    ) -> Contains
    {
        Contains(self.first <= line && line <= self.last)
    }
}

/// Where a definition starts.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct Position
{
    /// The source file, relative to the workspace root when inside it.
    pub file: String,
    /// The line, counted from one.
    pub line: LineNumber,
    /// The column, counted from one.
    pub column: ColumnNumber,
}

/// One item the policy library indexed.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Item
{
    /// The definition path, starting with the crate's name.
    pub path: String,
    /// Where the definition starts.
    pub position: Position,
    /// The lines the item spans with its attributes and documentation.
    pub extent: LineSpan,
    /// The lines the item's documentation spans.
    pub docs: Maybe<LineSpan, documentation::Undocumented>,
    /// The fingerprint of the item's source text.
    pub revision: String,
}

/// How a specification names an item.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum Naming
{
    /// An executable `#[spec]` clause resolves to the item.
    Executable,
    /// A documentation clause links the item.
    Prose,
}

/// One named dependency of one specification clause.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct Edge
{
    /// The specified item's path.
    pub specification: String,
    /// The clause key: `requires`, `ensures`, `errors`, …
    pub clause: String,
    /// Whether the clause is executable or prose.
    pub naming: Naming,
    /// The named item's path.
    pub target: String,
}

/// The items of a workspace and the clauses that name them.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Graph
{
    /// Every indexed item, by path.
    pub items: BTreeMap<String, Item>,
    /// Every clause's named dependencies.
    pub edges: BTreeSet<Edge>,
    /// The source lines of each prose clause that carries a link, by
    /// specification path and clause key.
    pub prose_clauses: BTreeMap<(String, String), LineSpan>,
    /// What the body and the signature of each item name, read backwards.
    pub uses: Uses,
}

/// The name that the `use` record of a test lists: the descriptor that the
/// test harness reads.
const TEST_DESCRIPTOR: &str = "test::types::TestDescAndFn";

/// The place of one path in [`Uses`].
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[repr(transparent)]
struct Slot(usize);

/// The call graph of the records, read backwards: for each name that a `use`
/// record lists, the items whose body or signature names it, and the items
/// that are tests.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Uses
{
    /// The slot of each path that a `use` record holds or lists.
    slots: HashMap<String, Slot>,
    /// The path of each slot.
    paths: Vec<String>,
    /// For each slot, the slots of the items whose `use` record lists it.
    users: Vec<Vec<Slot>>,
    /// The slots of the items whose `use` record lists [`TEST_DESCRIPTOR`].
    tests: BTreeSet<Slot>,
}

impl Uses
{
    /// The slot of `path`, added when the graph has none.
    ///
    /// # Specification
    /// trivial.
    ///
    /// # Cost
    /// - allocation: the path and its entry, growth within the paths of the
    ///   records
    fn slot(
        &mut self,
        path: ItemPath<'_>,
    ) -> Slot
    {
        if let Some(&slot) = self.slots.get(path.0) {
            return slot;
        }
        let slot = Slot(self.paths.len());
        self.slots.insert(path.0.to_owned(), slot);
        self.paths.push(path.0.to_owned());
        self.users.push(Vec::new());
        slot
    }

    /// Record that the body or the signature of `item` names each of `names`.
    ///
    /// # Specification
    /// - ensures: `item` stands among the users of each of `names`, and among
    ///   the tests when `names` holds [`TEST_DESCRIPTOR`].
    /// - panics: none.
    /// - executable: none — the outcome is the change of the graph.
    ///
    /// # Adequacy
    /// - hypothesis: L3 — a test that names a function that names a changed
    ///   item reaches it, and a test of a separate chain does not.
    /// - witness: `evidence::tests::a_test_reaches_each_item_its_calls_name`
    ///
    /// # Cost
    /// - allocation: an entry for each name, growth within the records
    #[inline]
    pub fn add(
        &mut self,
        item: ItemPath<'_>,
        names: &[String],
    )
    {
        let user = self.slot(item);
        for name in names {
            if name == TEST_DESCRIPTOR {
                self.tests.insert(user);
            }
            let used = self.slot(ItemPath::from(name));
            if let Some(users) = self.users.get_mut(used.0) {
                users.push(user);
            }
        }
    }

    /// Each test whose body reaches an item of `changed` through the names of
    /// the records, with the first item of `changed` that it reaches.
    ///
    /// # Specification
    /// - ensures: a test of the records stands in the map exactly when a chain
    ///   of `use` records leads from it to an item of `changed`; its value is
    ///   the item of `changed` that a search of the users in the order of
    ///   `changed` reaches it from first. A test of `changed` reaches itself.
    /// - panics: none.
    /// - executable: none — the outcome is a search of the graph.
    ///
    /// # Adequacy
    /// - hypothesis: L3 — a test that names a function that names a changed
    ///   item reaches it, and a test of a separate chain does not.
    /// - witness: `evidence::tests::a_test_reaches_each_item_its_calls_name`
    ///
    /// # Cost
    /// - allocation: one mark for each path, and the queue and the map, growth
    ///   within the paths of the records
    #[inline]
    #[must_use]
    pub fn reaching<'path, Changed>(
        &self,
        changed: Changed,
    ) -> BTreeMap<ItemPath<'_>, ItemPath<'_>>
    where
        Changed: IntoIterator<Item = ItemPath<'path>>,
    {
        let mut from: Vec<Option<Slot>> = vec![None; self.paths.len()];
        let mut queue = alloc::collections::VecDeque::new();
        for path in changed {
            if let Some(&slot) = self.slots.get(path.0)
                && let Some(mark) = from.get_mut(slot.0)
                && mark.is_none()
            {
                *mark = Some(slot);
                queue.push_back(slot);
            }
        }
        while let Some(slot) = queue.pop_front() {
            let origin = from.get(slot.0).copied().flatten();
            for &user in self.users.get(slot.0).map_or(&[][..], Vec::as_slice) {
                if let Some(mark) = from.get_mut(user.0)
                    && mark.is_none()
                {
                    *mark = origin;
                    queue.push_back(user);
                }
            }
        }
        self.tests
            .iter()
            .filter_map(|&test| {
                let origin = from.get(test.0).copied().flatten()?;
                Some((
                    ItemPath(self.paths.get(test.0)?),
                    ItemPath(self.paths.get(origin.0)?),
                ))
            })
            .collect()
    }
}

/// One link written in a documentation clause.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct ClauseLink
{
    /// The clause key.
    pub clause: String,
    /// The destination as rustdoc's `links` table keys it.
    pub destination: String,
    /// The source lines of the whole clause.
    pub lines: LineSpan,
}

/// One documentation line with its source line.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DocumentationLine
{
    /// The source line.
    pub line: LineNumber,
    /// The text after the doc-comment marker and one space.
    pub text: String,
}

/// The items of a graph by the position where each starts and by the tail of
/// each path, so that a join reads no item that it does not name.
struct Lookup<'items>
{
    /// Every indexed item, by path.
    items: &'items BTreeMap<String, Item>,
    /// The first path, in path order, of the items that start at each
    /// position.
    starts: HashMap<&'items Position, &'items str>,
    /// The paths, in path order, by the text after the last `:` of each.
    tails: HashMap<&'items str, Vec<&'items str>>,
}

impl<'items> Lookup<'items>
{
    /// The lookup of `items`.
    ///
    /// # Specification
    /// - ensures: `starts` maps each position of an item to the first path in
    ///   path order of the items at that position, and `tails` maps each
    ///   [`tail`] of a path to the paths with that tail, in path order.
    /// - panics: none.
    /// - executable: none — the outcome is two maps that a predicate would
    ///   build again.
    ///
    /// # Adequacy
    /// - hypothesis: L3 — a lookup over paths that share a position and a tail
    ///   gives the first path at the position and each path that ends with a
    ///   suffix, as a scan of each path gives them.
    /// - witness: `evidence::tests::the_lookup_gives_what_a_scan_of_each_item_gives`
    ///
    /// # Cost
    /// - allocation: one entry for each item in each map, growth within the
    ///   items
    fn new(items: &'items BTreeMap<String, Item>) -> Self
    {
        let mut starts: HashMap<&Position, &str> = HashMap::with_capacity(items.len());
        let mut tails: HashMap<&str, Vec<&str>> = HashMap::new();
        for (path, item) in items {
            starts.entry(&item.position).or_insert(path.as_str());
            tails
                .entry(tail(ItemPath::from(path)).0)
                .or_default()
                .push(path.as_str());
        }
        Self {
            items,
            starts,
            tails,
        }
    }

    /// The item whose definition starts at a source position.
    ///
    /// # Specification
    /// - ensures: `Present` with the first path, in path order, of the items
    ///   recorded at `position`; `Absent(Unindexed::NoItem)` when none is.
    /// - panics: none.
    ///
    /// # Adequacy
    /// - hypothesis: L3 — the fixture's rustdoc items join to their records
    ///   only through their position; the expected prose edges appear. Two
    ///   items at one position give the first in path order.
    /// - witness: `gates::obligations::the_fixture_names_its_clause_items_and_nothing_else`
    /// - witness: `evidence::tests::the_lookup_gives_what_a_scan_of_each_item_gives`
    #[spec(ensures: |ref output| match *output {
        Maybe::Present(path) => self.items.get(path.0).is_some_and(|item| item.position == *position),
        Maybe::Absent(_) => true,
    })]
    fn item_at(
        &self,
        position: &Position,
    ) -> Maybe<ItemPath<'items>, position::Unindexed>
    {
        self.starts
            .get(position)
            .map_or(Maybe::Absent(position::Unindexed::NoItem), |&path| {
                Maybe::Present(ItemPath(path))
            })
    }

    /// The paths that end with `suffix`, in path order.
    ///
    /// # Specification
    /// - requires: `suffix` holds a `:`.
    /// - ensures: each path of the items that ends with `suffix`, as a scan of
    ///   each path in path order gives them. A path that ends with `suffix` has
    ///   the [`tail`] of `suffix`, because its last `:` lies in `suffix`.
    /// - panics: none.
    /// - executable: none — the outcome is an iterator.
    ///
    /// # Adequacy
    /// - hypothesis: L3 — suffixes of one segment, of two segments, of a
    ///   qualified path and of a run of three colons give the paths of a scan.
    /// - witness: `evidence::tests::the_lookup_gives_what_a_scan_of_each_item_gives`
    fn ending<'suffix>(
        &self,
        suffix: ItemPath<'suffix>,
    ) -> impl Iterator<Item = ItemPath<'items>> + use<'_, 'items, 'suffix>
    {
        self.tails
            .get(tail(suffix).0)
            .map_or(&[][..], Vec::as_slice)
            .iter()
            .filter(move |path| path.ends_with(suffix.0))
            .map(|&path| ItemPath(path))
    }
}

/// The text of `path` after its last `:`, or all of `path` with no `:`.
///
/// # Specification
/// trivial.
fn tail(path: ItemPath<'_>) -> ItemPath<'_>
{
    ItemPath(path.0.rsplit(':').next().unwrap_or(path.0))
}

/// Read the policy library's records into a graph of items and executable
/// edges.
///
/// # Specification
/// - requires: `directory` holds the JSON-lines files the policy library wrote
///   with its `evidence_directory` set, and `root` is the workspace root they
///   describe.
/// - ensures: every `item` record of every `.jsonl` file becomes an item, keyed
///   by path, the first record of a path winning; its file is made relative to
///   `root` when it lies inside it. Every `clause` record yields one executable
///   edge per name it lists. A `use` record states what an item's body and
///   signature name, and it goes into the call graph [`Uses`], which the
///   selection of tests reads and no obligation reads.
/// - fails: [`GateError::Io`] when the directory or a file cannot be read,
///   [`GateError::Parse`] when a line is not a record.
/// - panics: none.
///
/// # Errors
/// [`GateError::Io`] for an unreadable directory or file;
/// [`GateError::Parse`] for a malformed record.
///
/// # Adequacy
/// - hypothesis: L3 — the fixture's pinned records produce exactly its
///   executable edges; a malformed record is refused, not skipped.
/// - witness: `gates::obligations::the_fixture_names_its_clause_items_and_nothing_else`
/// - witness: `gates::obligations::a_malformed_record_is_an_operational_error`
#[inline]
#[spec(ensures: |ref output| output.as_ref().is_ok_and(|graph| graph.edges.iter().all(|edge| edge.naming == Naming::Executable)) || matches!(output, &Err(GateError::Io { .. } | GateError::Parse { .. })))]
pub fn read_records(
    directory: &Path,
    root: &Path,
) -> Result<Graph, GateError>
{
    let files = files_with_extension(directory, FileExtension("jsonl"))?;
    let mut graph = Graph::default();
    for read in each_file(&files, |path| records_of(path, root)) {
        let (items, edges, uses) = read?;
        for item in items {
            graph.items.entry(item.path.clone()).or_insert(item);
        }
        graph.edges.extend(edges);
        for (item, names) in uses {
            graph.uses.add(ItemPath::from(&item), &names);
        }
    }
    Ok(graph)
}

/// The records of one file of the policy library: its items, the executable
/// edges of its clauses and the names of its `use` records, in the order of
/// its lines.
///
/// # Specification
/// - ensures: as [`read_records`] for the one file `path`, with each item in
///   the order of its line.
/// - fails: [`GateError::Io`] when the file cannot be read,
///   [`GateError::Parse`] when a line is not a record.
/// - panics: none.
/// - executable: none — the outcome is the records of a file.
///
/// # Errors
/// As `fails` lists.
///
/// # Adequacy
/// - hypothesis: L3 — the fixture's pinned records produce exactly its
///   executable edges; a malformed record is refused, not skipped.
/// - witness: `gates::obligations::the_fixture_names_its_clause_items_and_nothing_else`
/// - witness: `gates::obligations::a_malformed_record_is_an_operational_error`
///
/// # Cost
/// - allocation: the text of the file, and the items, the edges and the names
///   of its records, growth within the file
#[cfg_attr(
    dylint_lib = "quenchant_dylints",
    expect(
        clone_in_loop,
        reason = "each edge owns its names; gandr-lang/gandr#7673 shares them"
    )
)]
fn records_of(
    path: &Path,
    root: &Path,
) -> Result<Records, GateError>
{
    let text = std::fs::read_to_string(path)
        .map_err(|error| GateError::io(path, ErrorMessage::from(&error.to_string())))?;
    let mut items = Vec::new();
    let mut edges = Vec::new();
    let mut uses = Vec::new();
    for line in text.lines().filter(|line| !line.trim().is_empty()) {
        let record: serde_json::Value = serde_json::from_str(line)
            .map_err(|error| GateError::parse(path, ErrorMessage::from(&error.to_string())))?;
        match record.get("record").and_then(serde_json::Value::as_str) {
            Some("item") => {
                items.push(
                    item_from_record(&record, root)
                        .map_err(|message| GateError::parse(path, ErrorMessage::from(&message)))?,
                );
            },
            Some("clause") => {
                let (Some(specification), Some(clause), Some(names)) = (
                    record.get("item").and_then(serde_json::Value::as_str),
                    record.get("clause").and_then(serde_json::Value::as_str),
                    record.get("names").and_then(serde_json::Value::as_array),
                )
                else {
                    return Err(GateError::parse(
                        path,
                        "a clause record needs `item`, `clause` and `names`".into(),
                    ));
                };
                for name in names.iter().filter_map(serde_json::Value::as_str) {
                    edges.push(Edge {
                        specification: specification.to_owned(),
                        clause: clause.to_owned(),
                        naming: Naming::Executable,
                        target: name.to_owned(),
                    });
                }
            },
            Some("use") => {
                let (Some(item), Some(names)) = (
                    record.get("item").and_then(serde_json::Value::as_str),
                    record.get("names").and_then(serde_json::Value::as_array),
                )
                else {
                    return Err(GateError::parse(
                        path,
                        "a use record needs `item` and `names`".into(),
                    ));
                };
                uses.push((
                    item.to_owned(),
                    names
                        .iter()
                        .filter_map(serde_json::Value::as_str)
                        .map(str::to_owned)
                        .collect(),
                ));
            },
            _ => {
                return Err(GateError::parse(
                    path,
                    "a record is not an `item`, a `clause` or a `use` record".into(),
                ));
            },
        }
    }
    Ok((items, edges, uses))
}

/// The records of one file: its items, the executable edges of its clauses,
/// and each item of a `use` record with the names that it lists.
type Records = (Vec<Item>, Vec<Edge>, Vec<(String, Vec<String>)>);

/// The most workers of [`each_file`]. Each worker holds the parse of one file,
/// so the peak of the memory follows the count of the workers.
const WIDEST: usize = 8;

/// The result of `work` for each file of `files`, in the order of `files`.
/// The files share at most [`WIDEST`] cores of the host.
///
/// # Specification
/// - ensures: one result for each file, the result of `work` for the file at
///   the same index of `files`.
/// - panics: when `work` panics.
/// - executable: none — the outcome is the results of `work`.
///
/// # Adequacy
/// - hypothesis: L3 — the records and the rustdoc files of the fixtures give
///   the edges of a read of one file after the next.
/// - witness: `gates::obligations::the_fixture_names_its_clause_items_and_nothing_else`
/// - witness: `gates::obligations::the_tag_table_replay_lists_both_preconditions`
/// - witness: `evidence::tests::each_file_gives_its_results_in_the_order_of_the_files`
///
/// # Cost
/// - allocation: one thread for each core up to [`WIDEST`] and to the count of
///   `files`, and the results, growth within `files`
fn each_file<Work, Output>(
    files: &[PathBuf],
    work: Work,
) -> Vec<Output>
where
    Work: Fn(&Path) -> Output + Sync,
    Output: Send,
{
    let width = std::thread::available_parallelism()
        .map_or(1, NonZero::get)
        .min(WIDEST)
        .min(files.len());
    let next = AtomicUsize::new(0);
    let mut results: Vec<Option<Output>> =
        core::iter::repeat_with(|| None).take(files.len()).collect();
    std::thread::scope(|scope| {
        let workers: Vec<_> = core::iter::repeat_with(|| {
            scope.spawn(|| {
                let mut done = Vec::new();
                loop {
                    let at = next.fetch_add(1, Ordering::Relaxed);
                    let Some(file) = files.get(at)
                    else {
                        break done;
                    };
                    done.push((at, work(file)));
                }
            })
        })
        .take(width)
        .collect();
        for worker in workers {
            let done = worker
                .join()
                .unwrap_or_else(|payload| std::panic::resume_unwind(payload));
            for (at, output) in done {
                if let Some(slot) = results.get_mut(at) {
                    *slot = Some(output);
                }
            }
        }
    });
    results.into_iter().flatten().collect()
}

/// Build one item from its record.
///
/// # Specification
/// - ensures: `Ok` exactly when the record carries a string `path`, `file` and
///   `revision`, positive `line`, `column`, `start` and `end` with `start` at
///   most `end`, and `docs` that is `null` or a pair of lines; the file is made
///   relative to `root` when it lies inside it.
/// - fails: a message naming the first malformed field.
/// - panics: none.
///
/// # Adequacy
/// - hypothesis: L3 — a record missing its revision is refused with the field's
///   name.
/// - witness: `gates::obligations::a_malformed_record_is_an_operational_error`
#[spec(ensures: |ref output| output.as_ref().is_ok_and(|item| item.extent.first <= item.extent.last) || output.is_err())]
fn item_from_record(
    record: &serde_json::Value,
    root: &Path,
) -> Result<Item, String>
{
    let text = |field: &str| {
        record
            .get(field)
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned)
            .ok_or_else(|| format!("an item record needs a string `{field}`"))
    };
    let number = |field: &str| {
        record
            .get(field)
            .and_then(serde_json::Value::as_u64)
            .and_then(|value| usize::try_from(value).ok())
            .filter(|&value| value > 0_usize)
            .map(LineNumber)
            .ok_or_else(|| format!("an item record needs a positive `{field}`"))
    };
    let first = number("start")?;
    let last = number("end")?;
    if last < first {
        return Err("an item record ends before it starts".to_owned());
    }
    let docs = match *record.get("docs").unwrap_or(&serde_json::Value::Null) {
        serde_json::Value::Null => Maybe::Absent(documentation::Undocumented::NoDocumentation),
        serde_json::Value::Array(ref pair) => {
            let lines: Vec<usize> = pair
                .iter()
                .filter_map(serde_json::Value::as_u64)
                .filter_map(|value| usize::try_from(value).ok())
                .collect();
            let &[docs_first, docs_last] = lines.as_slice()
            else {
                return Err("an item record's `docs` is a pair of lines".to_owned());
            };
            Maybe::Present(LineSpan {
                first: LineNumber(docs_first),
                last: LineNumber(docs_last),
            })
        },
        serde_json::Value::Bool(_)
        | serde_json::Value::Number(_)
        | serde_json::Value::String(_)
        | serde_json::Value::Object(_) => {
            return Err("an item record's `docs` is a pair of lines or null".to_owned());
        },
    };
    Ok(Item {
        path: text("path")?,
        position: Position {
            file: relative(SourceText::from(&text("file")?), root),
            line: number("line")?,
            column: ColumnNumber(number("column")?.0),
        },
        extent: LineSpan { first, last },
        docs,
        revision: text("revision")?,
    })
}

/// Add the prose edges rustdoc's JSON output resolves.
///
/// # Specification
/// - requires: `graph` holds the records of the same workspace revision the
///   rustdoc output describes, and `root` is that workspace's root.
/// - ensures: for every local rustdoc item joined to a record by position,
///   every link [`clause_links`] finds in a clause of the record's
///   documentation, and that rustdoc resolved, adds one prose edge per item
///   [`link_targets`] names, and records the clause's lines.
/// - provides: links rustdoc did not resolve, links outside clauses and links
///   to items without a record add nothing.
/// - fails: [`GateError::Io`] when a file cannot be read and
///   [`GateError::Parse`] when one is not rustdoc JSON.
/// - panics: none.
/// - executable: none — the outcome is the mutation of `graph`, which the
///   predicate cannot compare with its prior state without a copy.
///
/// # Errors
/// [`GateError::Io`] for an unreadable file; [`GateError::Parse`] for one
/// that is not rustdoc JSON.
///
/// # Adequacy
/// - hypothesis: L3 — the fixture's prose clause links one item, its summary
///   and adequacy sections link others; only the clause's link becomes an edge.
/// - witness: `gates::obligations::the_fixture_names_its_clause_items_and_nothing_else`
#[inline]
pub fn read_prose(
    graph: &mut Graph,
    directory: &Path,
    root: &Path,
) -> Result<(), GateError>
{
    let files = files_with_extension(directory, FileExtension("json"))?;
    let Graph {
        ref items,
        ref mut edges,
        ref mut prose_clauses,
        ..
    } = *graph;
    let lookup = Lookup::new(items);
    let recorded: BTreeSet<String> = items
        .keys()
        .filter_map(|path| path.trim_start_matches('<').split("::").next())
        .map(str::to_owned)
        .collect();
    for read in each_file(&files, |path| prose_of(path, (&lookup, &recorded), root)) {
        for (edge, lines) in read? {
            prose_clauses.insert((edge.specification.clone(), edge.clause.clone()), lines);
            edges.insert(edge);
        }
    }
    Ok(())
}

/// The prose edges of one rustdoc file, each with the lines of its clause, in
/// the order of the entries of the file and of their links.
///
/// # Specification
/// - requires: `lookup` indexes the records of the workspace revision that the
///   file describes, `recorded` holds the crate of each recorded path, and
///   `root` is the root of that workspace.
/// - ensures: as [`read_prose`] for the one file `path`, in the order in which
///   [`read_prose`] adds the edges.
/// - fails: [`GateError::Io`] when a file cannot be read and
///   [`GateError::Parse`] when `path` is not rustdoc JSON.
/// - panics: none.
/// - executable: none — the outcome joins the file to the records.
///
/// # Errors
/// As `fails` lists.
///
/// # Adequacy
/// - hypothesis: L3 — the fixture's prose clause links one item, its summary
///   and adequacy sections link others; only the clause's link becomes an edge.
/// - witness: `gates::obligations::the_fixture_names_its_clause_items_and_nothing_else`
///
/// # Cost
/// - allocation: the text and the parse of the file, the lines of each source
///   that it reads, and the edges, growth within the file
#[cfg_attr(
    dylint_lib = "quenchant_dylints",
    expect(
        clone_in_loop,
        reason = "each edge owns its names; gandr-lang/gandr#7673 shares them"
    )
)]
fn prose_of(
    path: &Path,
    (lookup, recorded): (&Lookup<'_>, &BTreeSet<String>),
    root: &Path,
) -> Result<Vec<(Edge, LineSpan)>, GateError>
{
    let text = std::fs::read_to_string(path)
        .map_err(|error| GateError::io(path, ErrorMessage::from(&error.to_string())))?;
    let document: serde_json::Value = serde_json::from_str(&text)
        .map_err(|error| GateError::parse(path, ErrorMessage::from(&error.to_string())))?;
    let (Some(index), Some(paths)) = (
        document.get("index").and_then(serde_json::Value::as_object),
        document.get("paths").and_then(serde_json::Value::as_object),
    )
    else {
        return Err(GateError::parse(
            path,
            "rustdoc JSON needs an `index` and a `paths` table".into(),
        ));
    };
    let outside = document
        .get("external_crates")
        .and_then(serde_json::Value::as_object)
        .map_or_default(|crates| {
            crates
                .iter()
                .filter(|&(_, krate)| {
                    krate
                        .get("name")
                        .and_then(serde_json::Value::as_str)
                        .is_none_or(|name| !recorded.contains(name))
                })
                .map(|(id, _)| id.clone())
                .collect()
        });
    let tables = RustdocTables {
        index,
        paths,
        outside,
    };
    let mut sources: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    let mut found_edges = Vec::new();
    for entry in index.values() {
        let Some(links) = entry
            .get("links")
            .and_then(serde_json::Value::as_object)
            .filter(|links| !links.is_empty())
        else {
            continue;
        };
        let Maybe::Present(found) = rustdoc_position(entry, root)
        else {
            continue;
        };
        let Maybe::Present(specification) = lookup.item_at(&found)
        else {
            continue;
        };
        let Some(item) = lookup.items.get(specification.0)
        else {
            continue;
        };
        let Maybe::Present(docs) = item.docs
        else {
            continue;
        };
        if !sources.contains_key(item.position.file.as_str()) {
            let file = root.join(&item.position.file);
            let source = std::fs::read_to_string(&file)
                .map_err(|error| GateError::io(&file, ErrorMessage::from(&error.to_string())))?;
            sources.insert(
                item.position.file.as_str(),
                source.lines().map(str::to_owned).collect(),
            );
        }
        let lines = sources
            .get(item.position.file.as_str())
            .map_or_default(|source| documentation_lines(source, docs));
        for link in clause_links(&lines) {
            let Some(target) = links.get(&link.destination)
            else {
                continue;
            };
            let targets = link_targets(
                lookup,
                &tables,
                target,
                DocText::from(&link.destination),
                root,
            );
            for resolved in targets {
                found_edges.push((
                    Edge {
                        specification: specification.0.to_owned(),
                        clause: link.clause.clone(),
                        naming: Naming::Prose,
                        target: resolved,
                    },
                    link.lines,
                ));
            }
        }
    }
    Ok(found_edges)
}

/// The tables of one crate's rustdoc JSON that resolve a link.
struct RustdocTables<'json>
{
    /// Local items by id.
    index: &'json serde_json::Map<String, serde_json::Value>,
    /// Item paths by id, foreign items included.
    paths: &'json serde_json::Map<String, serde_json::Value>,
    /// The ids of the external crates no record belongs to.
    outside: BTreeSet<String>,
}

/// The workspace items a resolved rustdoc link names.
///
/// # Specification
/// - ensures: a target in the crate's index with a span names the item recorded
///   at that position; a target in the `paths` table of a crate some record
///   belongs to names the recorded item with that path, or, failing that, every
///   recorded item of the same crate with the same last segment; any other
///   target, written with at least two path segments, names every recorded item
///   whose path ends, segment by segment, with the written link stripped of
///   backticks, a disambiguator and a call or macro suffix.
/// - provides: an empty set for a target in the `paths` table of a crate no
///   record belongs to, whatever path it is listed under (rustdoc lists a
///   standard-library variant under a local alias of its enum), and for a
///   target in neither table written as one bare segment: rustdoc's JSON
///   describes neither a prelude item (`Ok`, `Err`, `Some`, `None`) nor a
///   dependency's variant, field or associated item, so a bare name cannot tell
///   them apart, and matching it by its last segment would name every workspace
///   item spelled alike.
/// - panics: none.
/// - executable: none — the outcome joins three tables; a predicate would
///   repeat the join.
///
/// # Adequacy
/// - hypothesis: L3 — the fixture links a local constant; the replay fixture
///   links a table from functions in the same crate; each resolves to exactly
///   its item. The foreign fixture links the prelude's `Ok` and `Err` beside
///   its own `<Daily as FromStr>::Err`, and resolves to nothing.
/// - witness: `gates::obligations::the_fixture_names_its_clause_items_and_nothing_else`
/// - witness: `gates::obligations::the_tag_table_replay_lists_both_preconditions`
/// - witness: `gates::obligations::a_link_to_a_foreign_item_names_no_workspace_item`
fn link_targets(
    lookup: &Lookup<'_>,
    tables: &RustdocTables<'_>,
    target: &serde_json::Value,
    written: DocText<'_>,
    root: &Path,
) -> BTreeSet<String>
{
    let id = target
        .as_str()
        .map_or_else(|| target.to_string(), str::to_owned);
    if let Some(local) = tables.index.get(&id)
        && let Maybe::Present(found) = rustdoc_position(local, root)
    {
        return match lookup.item_at(&found) {
            Maybe::Present(path) => BTreeSet::from([path.0.to_owned()]),
            Maybe::Absent(_) => BTreeSet::new(),
        };
    }
    if let Some(summary) = tables.paths.get(&id)
        && let Some(segments) = summary.get("path").and_then(serde_json::Value::as_array)
    {
        if summary
            .get("crate_id")
            .is_some_and(|krate| tables.outside.contains(&krate.to_string()))
        {
            return BTreeSet::new();
        }
        let segments: Vec<&str> = segments
            .iter()
            .filter_map(serde_json::Value::as_str)
            .collect();
        let path = segments.join("::");
        if lookup.items.contains_key(&path) {
            return BTreeSet::from([path]);
        }
        let (Some(krate), Some(last)) = (segments.first(), segments.last())
        else {
            return BTreeSet::new();
        };
        let prefix = format!("{krate}::");
        let suffix = format!("::{last}");
        return lookup
            .ending(ItemPath(&suffix))
            .filter(|candidate| candidate.0.starts_with(&prefix))
            .map(|candidate| candidate.0.to_owned())
            .collect();
    }
    let unquoted = written.0.trim_matches('`');
    let spelled = unquoted
        .split_once('@')
        .map_or(unquoted, |(_, name)| name)
        .trim_end_matches("()")
        .trim_end_matches('!');
    if !spelled.contains("::") {
        return BTreeSet::new();
    }
    let suffix = format!("::{spelled}");
    lookup
        .ending(ItemPath(&suffix))
        .map(|path| path.0.to_owned())
        .collect()
}

/// Where rustdoc places an item.
///
/// # Specification
/// - ensures: `Present` exactly when the entry carries a `span` with a string
///   `filename` and a `begin` pair of numbers; the file is made relative to
///   `root` when it lies inside it.
/// - provides: `position::Unindexed::NoSpan` otherwise.
/// - panics: none.
/// - executable: none — the outcome is a projection of an untyped JSON value.
///
/// # Adequacy
/// - hypothesis: L3 — every fixture prose edge is found through this position;
///   a wrong projection loses the edge.
/// - witness: `gates::obligations::the_fixture_names_its_clause_items_and_nothing_else`
fn rustdoc_position(
    entry: &serde_json::Value,
    root: &Path,
) -> Maybe<Position, position::Unindexed>
{
    let span = entry.get("span");
    let file = span
        .and_then(|span| span.get("filename"))
        .and_then(serde_json::Value::as_str);
    let begin: Vec<usize> = span
        .and_then(|span| span.get("begin"))
        .and_then(serde_json::Value::as_array)
        .map_or_default(|begin| {
            begin
                .iter()
                .filter_map(serde_json::Value::as_u64)
                .filter_map(|value| usize::try_from(value).ok())
                .collect()
        });
    match (file, begin.as_slice()) {
        (Some(file), &[line, column]) => Maybe::Present(Position {
            file: relative(SourceText::from(file), root),
            line: LineNumber(line),
            column: ColumnNumber(column),
        }),
        _ => Maybe::Absent(position::Unindexed::NoSpan),
    }
}

/// Write a source path relative to the workspace root when it lies inside it.
///
/// # Specification
/// - ensures: an absolute path under `root` loses that prefix; any other path
///   is returned as written.
/// - panics: none.
///
/// # Adequacy
/// - hypothesis: L3 — the fixture's records spell the file absolutely and its
///   rustdoc output relatively, and the two still join.
/// - witness: `gates::obligations::the_fixture_names_its_clause_items_and_nothing_else`
#[spec(ensures: |ref output| Path::new(file.0).strip_prefix(root).is_ok() || output == file.0)]
fn relative(
    file: SourceText<'_>,
    root: &Path,
) -> String
{
    Path::new(file.0).strip_prefix(root).map_or_else(
        |_| file.0.to_owned(),
        |inside| inside.to_string_lossy().into_owned(),
    )
}

/// Every file of a directory with an extension, sorted.
///
/// # Specification
/// - ensures: returns the directory's regular entries whose extension is
///   `extension`, without descending, in sorted order.
/// - fails: [`GateError::Io`] when the directory cannot be listed.
/// - panics: none.
///
/// # Errors
/// [`GateError::Io`] when the directory cannot be listed.
///
/// # Adequacy
/// - hypothesis: L3 — the fixture's records and rustdoc output are found in
///   directories beside files of other kinds.
/// - witness: `gates::obligations::the_fixture_names_its_clause_items_and_nothing_else`
#[spec(ensures: |ref output| output.as_ref().is_ok_and(|files| files.is_sorted() && files.iter().all(|file| file.extension().is_some_and(|found| found == extension.0))) || matches!(output, &Err(GateError::Io { .. })))]
fn files_with_extension(
    directory: &Path,
    extension: FileExtension<'_>,
) -> Result<Vec<PathBuf>, GateError>
{
    let entries = std::fs::read_dir(directory)
        .map_err(|error| GateError::io(directory, ErrorMessage::from(&error.to_string())))?;
    let mut files = Vec::new();
    for entry in entries {
        let entry = entry
            .map_err(|error| GateError::io(directory, ErrorMessage::from(&error.to_string())))?;
        let path = entry.path();
        if path.is_file() && path.extension().is_some_and(|found| found == extension.0) {
            files.push(path);
        }
    }
    files.sort();
    Ok(files)
}

/// The documentation lines of an item, read from its source.
///
/// # Specification
/// - requires: `source` holds the item's file, one entry per line.
/// - ensures: returns, for each line of `docs` that is a `///` or `//!`
///   comment, the line and its text after the marker and one space, in source
///   order; attribute lines between doc lines are skipped.
/// - panics: none.
///
/// # Adequacy
/// - hypothesis: L3 — the fixture's clause link is found on its source line.
/// - witness: `gates::obligations::the_fixture_names_its_clause_items_and_nothing_else`
#[inline]
#[must_use]
#[spec(ensures: |ref output| output.iter().all(|line| docs.contains(line.line).0))]
pub fn documentation_lines(
    source: &[String],
    docs: LineSpan,
) -> Vec<DocumentationLine>
{
    let mut lines = Vec::new();
    for (offset, text) in source
        .iter()
        .enumerate()
        .skip(docs.first.0.saturating_sub(1_usize))
    {
        let line = LineNumber(offset.saturating_add(1_usize));
        if line > docs.last {
            break;
        }
        let trimmed = text.trim_start();
        let Some(rest) = trimmed
            .strip_prefix("///")
            .or_else(|| trimmed.strip_prefix("//!"))
        else {
            continue;
        };
        lines.push(DocumentationLine {
            line,
            text: rest.strip_prefix(' ').unwrap_or(rest).to_owned(),
        });
    }
    lines
}

/// Which clause each link of a documentation block sits in.
///
/// # Specification
/// - ensures: returns one entry per link inside a top-level bullet of a `#
///   Specification` section, keyed by the text before the bullet's first colon,
///   and per link anywhere in an `# Errors`, `# Panics`, `# Safety` or `#
///   Termination` section, keyed by the section's name in lower case; each
///   entry carries the destination as rustdoc keys it (the reference text,
///   backticks included, for a shortcut or collapsed reference without a
///   definition) and the source lines of its whole clause.
/// - provides: links in the summary, in other sections and in code are not
///   returned.
/// - panics: none.
///
/// # Adequacy
/// - hypothesis: L3 — the fixture links one item from a `requires` bullet and
///   others from its summary and adequacy section; only the first is returned.
/// - witness: `gates::obligations::the_fixture_names_its_clause_items_and_nothing_else`
#[inline]
#[must_use]
#[spec(ensures: |ref output| output.iter().all(|link| link.lines.first <= link.lines.last && !link.clause.is_empty()))]
pub fn clause_links(lines: &[DocumentationLine]) -> Vec<ClauseLink>
{
    let text = lines
        .iter()
        .map(|line| line.text.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    let mut starts = vec![0_usize];
    for (offset, character) in text.char_indices() {
        if character == '\n' {
            starts.push(offset.saturating_add(1_usize));
        }
    }
    let line_of = |offset: usize| {
        let index = starts
            .partition_point(|&start| start <= offset)
            .saturating_sub(1_usize);
        lines
            .get(index)
            .or_else(|| lines.last())
            .map_or(LineNumber(0_usize), |line| line.line)
    };
    // A reference without a definition resolves to its own text, backticks
    // included, as rustdoc keys it before resolving the text as a path; no
    // answer would leave a shortcut link as plain text and lose it.
    let reference_destination: fn(BrokenLink<'_>) -> Option<(CowStr<'_>, CowStr<'_>)> =
        |link| Some((link.reference, CowStr::Borrowed("")));
    let events: Vec<_> =
        Parser::new_with_broken_link_callback(&text, Options::empty(), Some(reference_destination))
            .into_offset_iter()
            .collect();
    let headings: Vec<usize> = events
        .iter()
        .filter(|pair| matches!(pair.0, Event::Start(Tag::Heading { .. })))
        .map(|pair| pair.1.start)
        .collect();
    let section_last = |from: usize| {
        headings.iter().find(|&&start| start > from).map_or_else(
            || line_of(text.len().saturating_sub(1_usize)),
            |&start| line_of(start.saturating_sub(1_usize)),
        )
    };
    let mut found = Vec::new();
    let mut section = Section::Other;
    let mut heading: Maybe<(String, usize), reading::Outside> =
        Maybe::Absent(reading::Outside::Outside);
    let mut depth = 0_usize;
    let mut clause: Maybe<(String, LineSpan), reading::Outside> =
        Maybe::Absent(reading::Outside::Outside);
    let mut key_pending = false;
    for (event, range) in events {
        #[expect(
            clippy::wildcard_enum_match_arm,
            reason = "`Event` is pulldown-cmark's event stream; only headings, lists, items, \
                      text and links move the clause being read"
        )]
        match event {
            Event::Start(Tag::Heading { .. }) => {
                heading = Maybe::Present((String::new(), range.start));
                clause = Maybe::Absent(reading::Outside::Outside);
                section = Section::Other;
            },
            Event::End(TagEnd::Heading(_)) => {
                let Maybe::Present((title, start)) =
                    core::mem::replace(&mut heading, Maybe::Absent(reading::Outside::Outside))
                else {
                    continue;
                };
                let title = title.trim();
                section = match title {
                    "Specification" => Section::Specification,
                    "Errors" | "Panics" | "Safety" | "Termination" => {
                        clause = Maybe::Present((title.to_lowercase(), LineSpan {
                            first: line_of(start),
                            last: section_last(start),
                        }));
                        Section::Whole
                    },
                    _ => Section::Other,
                };
            },
            Event::Start(Tag::List(_)) => depth = depth.saturating_add(1_usize),
            Event::End(TagEnd::List(_)) => depth = depth.saturating_sub(1_usize),
            Event::Start(Tag::Item) if depth == 1_usize && section == Section::Specification => {
                clause = Maybe::Present((String::new(), LineSpan {
                    first: line_of(range.start),
                    last: line_of(range.end.saturating_sub(1_usize)),
                }));
                key_pending = true;
            },
            Event::End(TagEnd::Item) if depth == 1_usize && section == Section::Specification => {
                clause = Maybe::Absent(reading::Outside::Outside);
                key_pending = false;
            },
            Event::Text(ref fragment) | Event::Code(ref fragment) => {
                if let Maybe::Present((ref mut title, _)) = heading {
                    title.push_str(fragment);
                }
                if key_pending && let Maybe::Present((ref mut key, _)) = clause {
                    key_pending = false;
                    fragment
                        .split(':')
                        .next()
                        .unwrap_or_default()
                        .trim()
                        .clone_into(key);
                }
            },
            Event::Start(Tag::Link { ref dest_url, .. }) => {
                if let Maybe::Present((ref key, lines)) = clause
                    && !key.is_empty()
                {
                    found.push(ClauseLink {
                        clause: key.clone(),
                        destination: dest_url.to_string(),
                        lines,
                    });
                }
            },
            _ => {},
        }
    }
    found
}

/// The documentation section a reader is in.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Section
{
    /// `# Specification`: clauses are its top-level bullets.
    Specification,
    /// A section that is one clause as a whole.
    Whole,
    /// The summary or a section that states no clause.
    Other,
}

/// The witnesses an item's `# Adequacy` section names.
///
/// # Specification
/// - requires: `source` is the complete text of `file`.
/// - ensures: returns the witness paths of the claims
///   [`crate::witnesses::witness_claims`] reads from `source` whose bullet lies
///   in `docs`, in source order.
/// - fails: [`GateError::Parse`] when `source` is not parseable Rust.
/// - panics: none.
///
/// # Errors
/// [`GateError::Parse`] when `source` does not parse.
///
/// # Adequacy
/// - hypothesis: L3 — the fixture's obligated specification lists its own
///   witness and not a neighbour's.
/// - witness: `gates::obligations::changing_a_named_item_obligates_the_specification`
#[inline]
#[spec(ensures: |ref output| output.is_ok() || matches!(output, &Err(GateError::Parse { .. })))]
pub fn witnesses_in(
    file: &Path,
    source: SourceText<'_>,
    docs: LineSpan,
) -> Result<Vec<String>, GateError>
{
    Ok(crate::witnesses::witness_claims(file, source)?
        .into_iter()
        .filter(|claim| docs.contains(claim.line).0)
        .map(|claim| claim.witness)
        .collect())
}

#[cfg(test)]
mod tests
{
    use super::*;

    /// An item at `path` that starts at `line` of `lib.rs`.
    ///
    /// # Specification
    /// trivial.
    fn item(
        path: ItemPath<'_>,
        line: LineNumber,
    ) -> (String, Item)
    {
        (path.0.to_owned(), Item {
            path: path.0.to_owned(),
            position: Position {
                file: "lib.rs".to_owned(),
                line,
                column: ColumnNumber(1),
            },
            extent: LineSpan {
                first: line,
                last: line,
            },
            docs: Maybe::Absent(documentation::Undocumented::NoDocumentation),
            revision: "0".to_owned(),
        })
    }

    #[test]
    fn the_lookup_gives_what_a_scan_of_each_item_gives()
    {
        let items: BTreeMap<String, Item> = [
            ("a::b::c", 1),
            ("a::bc", 2),
            ("x::c", 3),
            ("<a::T as b::U>::c", 4),
            ("a:::c", 5),
            ("c", 6),
            ("b::later", 7),
            ("b::earlier", 7),
        ]
        .into_iter()
        .map(|(path, line)| item(ItemPath(path), LineNumber(line)))
        .collect();
        let lookup = Lookup::new(&items);
        for suffix in [
            "::c", "::b::c", "::U>::c", ":::c", "::bc", "::later", "::d", "::",
        ] {
            let scanned: Vec<&str> = items
                .keys()
                .map(String::as_str)
                .filter(|path| path.ends_with(suffix))
                .collect();
            let looked: Vec<&str> = lookup.ending(ItemPath(suffix)).map(|path| path.0).collect();
            assert_eq!(looked, scanned, "the paths that end with {suffix:?}");
        }
        for line in 1 ..= 8 {
            let position = Position {
                file: "lib.rs".to_owned(),
                line: LineNumber(line),
                column: ColumnNumber(1),
            };
            let scanned = items
                .values()
                .find(|item| item.position == position)
                .map(|item| item.path.as_str());
            let looked = match lookup.item_at(&position) {
                Maybe::Present(path) => Some(path.0),
                Maybe::Absent(_) => None,
            };
            assert_eq!(looked, scanned, "the item at line {line}");
        }
    }

    #[test]
    fn a_test_reaches_each_item_its_calls_name()
    {
        let names =
            |list: &[&str]| -> Vec<String> { list.iter().map(|name| (*name).to_owned()).collect() };
        let mut uses = Uses::default();
        uses.add(ItemPath("k::changed"), &names(&["k::leaf"]));
        uses.add(ItemPath("k::caller"), &names(&["k::changed"]));
        uses.add(
            ItemPath("d::tests::through_a_caller"),
            &names(&[TEST_DESCRIPTOR, "k::caller"]),
        );
        uses.add(
            ItemPath("d::tests::of_a_callee"),
            &names(&[TEST_DESCRIPTOR, "k::leaf"]),
        );
        uses.add(ItemPath("k::other"), &names(&["k::changed_too"]));
        uses.add(
            ItemPath("d::tests::direct"),
            &names(&[TEST_DESCRIPTOR, "k::other", "k::changed"]),
        );
        uses.add(ItemPath("k::changed_too"), &names(&[TEST_DESCRIPTOR]));
        let reached: Vec<(&str, &str)> = uses
            .reaching([
                ItemPath("k::changed"),
                ItemPath("k::changed_too"),
                ItemPath("k::unrecorded"),
            ])
            .into_iter()
            .map(|(test, origin)| (test.0, origin.0))
            .collect();
        assert_eq!(
            reached,
            vec![
                ("d::tests::direct", "k::changed"),
                ("d::tests::through_a_caller", "k::changed"),
                ("k::changed_too", "k::changed_too"),
            ],
            "a test reaches a changed item through its callers, never through its callees"
        );
    }

    #[test]
    fn each_file_gives_its_results_in_the_order_of_the_files()
    {
        assert!(
            each_file(&[], |_| 0_u8).is_empty(),
            "no file gives no result"
        );
        let files: Vec<PathBuf> = (0_u32 .. 1000)
            .map(|at| PathBuf::from(at.to_string()))
            .collect();
        let named = each_file(&files, |file| {
            // A file of a low number takes more work, so the workers end out of
            // order.
            let rounds: u32 = file
                .to_str()
                .and_then(|name| name.parse().ok())
                .map_or(0, |at: u32| 1000_u32.saturating_sub(at));
            let spun = (0 .. rounds).fold(0_u64, |sum, round| sum.wrapping_add(u64::from(round)));
            (file.to_owned(), core::hint::black_box(spun))
        });
        let paths: Vec<PathBuf> = named.into_iter().map(|(path, _)| path).collect();
        assert_eq!(paths, files, "each result stands at the index of its file");
    }
}
