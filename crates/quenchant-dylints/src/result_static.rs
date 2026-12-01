//! A process static that holds computed results across runs, outside the
//! consumer's store.
//!
//! A workspace with one store keeps each computed result there: the store
//! keys it, bounds it and drops it. A `static` that collects results beside
//! the store keeps them for the life of the process, with no key the store
//! knows and no bound. The rule refuses a `static` whose type holds a
//! standard collection behind interior mutability: a `Mutex` or a `RwLock`
//! around a type that owns a collection, a `OnceLock` or a `LazyLock` whose
//! value is a collection, or an array of such cells. The fix is the store.
//!
//! The rule is `allow` by default: only a consumer that holds one store
//! selects it, with `-D result_static_needs_a_home` in its Dylint flags.
//!
//! # Boundaries
//!
//! The store itself, a cache installed over it and a read cache over files
//! state the store root that they front with `#[expect(
//! result_static_needs_a_home, reason = "fronts <store root>")]` on the
//! `static`. An expectation whose reason does not start with `fronts` and a
//! root, one without its reason, one on an enclosing module or crate and an
//! `allow` written in the source are refused.
//!
//! A process fact is admitted with no attribute: a value that a `OnceLock` or a
//! `LazyLock` sets once and that is no collection, such as a built grammar or a
//! policy, and a counter in an atomic. The walk reads the fields of a type
//! that the consumer defines, and the type arguments of a type of the standard
//! library. It stops at a reference, a pointer, a type parameter and an opaque
//! type. A `static` that a macro expands to and a `static` in a test are not
//! read.

use std::collections::HashSet;

use anodized::spec;
use clippy_utils::diagnostics::span_lint_hir;
use clippy_utils::is_in_test;
use quenchant_shape::shape::Maybe;
use rustc_hir::CRATE_HIR_ID;
use rustc_hir::Item;
use rustc_hir::ItemKind;
use rustc_lint::LateContext;
use rustc_lint::LateLintPass;
use rustc_lint::Level;
use rustc_lint::declare_lint;
use rustc_lint::declare_lint_pass;
use rustc_middle::lint::LintLevelSource;
use rustc_middle::ty;
use rustc_middle::ty::Ty;
use rustc_middle::ty::Unnormalized;
use rustc_span::Symbol;

use crate::answer_totality::ExceptionRefusals;
use crate::answer_totality::SiteException;
use crate::answer_totality::report_refusing;
use crate::answer_totality::site_exception;
use crate::semantic::DiagnosticText;

declare_lint! {
    /// ### What it does
    ///
    /// Refuses a `static` whose type holds a standard collection behind
    /// interior mutability: a `Mutex` or a `RwLock` around a type that owns
    /// a `Vec`, a `VecDeque`, a `BinaryHeap`, a `LinkedList` or a standard map
    /// or set; a `OnceLock`, a `OnceCell`, a `LazyLock` or a `LazyCell` whose
    /// value is such a collection; or an array of such cells.
    ///
    /// ### Why is this bad?
    ///
    /// The static keeps computed results for the life of the process, beside
    /// the consumer's store, with no key that the store knows and no bound.
    /// A consumer that holds one store selects the rule; it is `allow` by
    /// default.
    ///
    /// ### The exception
    ///
    /// The store, a cache installed over it and a read cache over files state
    /// the root that they front:
    /// `#[expect(result_static_needs_a_home, reason = "fronts <store root>")]`
    /// on the `static`.
    ///
    /// ### Example
    ///
    /// ```rust,ignore
    /// static STRATA: OnceLock<BTreeMap<Key, Strata>> = OnceLock::new();
    /// ```
    ///
    /// Use instead: keep the strata in the store, keyed by their inputs.
    pub RESULT_STATIC_NEEDS_A_HOME,
    Allow,
    "a process static holds computed results across runs, outside the store"
}

declare_lint_pass!(ResultStatic => [RESULT_STATIC_NEEDS_A_HOME]);

/// The message of every finding.
const MESSAGE: &str = "this static holds computed results across runs, outside the store";

/// The help every finding carries.
const HELP: &str = concat!(
    "keep the results in the store; the store, a cache over it or a read cache over files ",
    "states the root it fronts with ",
    "`#[expect(result_static_needs_a_home, reason = \"fronts <store root>\")]`",
);

/// The word that starts the reason of a stated owner.
const FRONTS: &str = "fronts ";

/// The refusals of an exception the site does not state properly.
const REFUSALS: ExceptionRefusals = ExceptionRefusals {
    inherited: DiagnosticText(concat!(
        "a result-static exception must be stated on the static: an ",
        "`#[expect(result_static_needs_a_home, ..)]` on an enclosing module or crate excepts ",
        "nothing inside it",
    )),
    unreasoned: DiagnosticText(concat!(
        "a result-static exception must name the store it fronts: write ",
        "`reason = \"fronts <store root>\"` on its `#[expect(result_static_needs_a_home, ..)]`",
    )),
    allowed: DiagnosticText(concat!(
        "a result static is admitted only by ",
        "`#[expect(result_static_needs_a_home, reason = \"fronts <store root>\")]`; an `allow` ",
        "names no store, nor fails when the static goes",
    )),
};

/// The refusal of a reason that names no store root.
const ROOTLESS: &str = concat!(
    "a result-static exception must name the store it fronts: its reason starts with ",
    "`fronts ` and the store root",
);

/// Whether a reading's condition holds.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(transparent)]
struct Holds(bool);

impl<'tcx> LateLintPass<'tcx> for ResultStatic
{
    /// Refuse a `static` that holds computed results, outside the tests.
    ///
    /// # Specification
    /// - ensures: reports a `static` item exactly when [`holds_results`]
    ///   answers `Present` for its type, the item comes from no macro expansion
    ///   and sits in no test; an exception the site does not state properly is
    ///   refused at the crate root ([`report_refusing`]), and an approved one
    ///   whose reason does not name a root ([`names_root`]) is refused there
    ///   too.
    /// - panics: none.
    /// - executable: none — rustc owns the lint levels and diagnostic emission.
    ///
    /// # Adequacy
    /// - hypothesis: L3 — the fixtures refuse a static of each wrapper kind and
    ///   an array of cells, accept a stated owner, a process fact, a counter
    ///   and a test, and refuse an unreasoned, a rootless, an inherited and an
    ///   allowed exception.
    /// - witness: `tests::ui_result_static`
    fn check_item(
        &mut self,
        cx: &LateContext<'tcx>,
        item: &'tcx Item<'tcx>,
    )
    {
        let ItemKind::Static(_, ident, ..) = item.kind
        else {
            return;
        };
        if item.span.from_expansion() || is_in_test(cx.tcx, item.hir_id()) {
            return;
        }
        let held = cx
            .tcx
            .type_of(item.owner_id)
            .instantiate_identity()
            .skip_norm_wip();
        let Maybe::Present(()) = holds_results(cx, held)
        else {
            return;
        };
        report_refusing(
            cx,
            RESULT_STATIC_NEEDS_A_HOME,
            item.hir_id(),
            ident.span,
            MESSAGE.to_owned(),
            DiagnosticText(HELP),
            &REFUSALS,
        );
        if matches!(
            site_exception(cx, RESULT_STATIC_NEEDS_A_HOME, item.hir_id()),
            SiteException::Approved
        ) && !names_root(cx, item).0
        {
            span_lint_hir(
                cx,
                RESULT_STATIC_NEEDS_A_HOME,
                CRATE_HIR_ID,
                ident.span,
                ROOTLESS,
            );
        }
    }
}

/// Whether the reason of the expectation in force at a `static` names the
/// store root that it fronts.
///
/// # Specification
/// - requires: the level of the lint at `item` is an expectation with a reason
///   that sits on `item`.
/// - ensures: answers affirmatively exactly when that reason starts with
///   [`FRONTS`] and holds a character other than white space after it.
/// - panics: none.
/// - executable: none — the reason is the compiler's lint-level map, which a
///   predicate could only read again.
///
/// # Adequacy
/// - hypothesis: L3 — the fixtures accept `fronts the store` and refuse a
///   reason that names no root.
/// - witness: `tests::ui_result_static`
fn names_root(
    cx: &LateContext<'_>,
    item: &Item<'_>,
) -> Holds
{
    let level = cx
        .tcx
        .lint_level_spec_at_node(RESULT_STATIC_NEEDS_A_HOME, item.hir_id());
    match (level.level(), level.src) {
        (
            Level::Expect,
            LintLevelSource::Node {
                reason: Some(reason),
                ..
            },
        ) => Holds(
            reason
                .as_str()
                .strip_prefix(FRONTS)
                .is_some_and(|root| !root.trim().is_empty()),
        ),
        _ => Holds(false),
    }
}

quenchant_shape::reason_enum! {
    /// A static can hold no computed result.
    mod holding_reading {
        /// Why the static is not refused.
        #[derive(Clone, Copy, Debug, Eq, PartialEq)]
        pub enum Held {
            /// No collection sits behind interior mutability in its type.
            NoResults,
        }
    }
}

/// How a component of a static's type is reached.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
enum Reach
{
    /// Through no interior-mutable cell.
    Plain,
    /// Through a cell that a run can change: a `Mutex`, a `RwLock`, a
    /// `RefCell`, a `Cell` or an `UnsafeCell`.
    Mutable,
}

/// The kind of standard type a walk step meets.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Standard
{
    /// An owning collection of elements or pairs.
    Collection,
    /// A cell that a run can change.
    MutableCell,
    /// A cell that is set once.
    OnceCell,
    /// Any other type of the standard library, whose type arguments are its
    /// components.
    Other,
}

/// Classify a type of the standard library by its name.
///
/// # Specification
/// - ensures: `Collection` for `Vec`, `VecDeque`, `BinaryHeap`, `LinkedList`,
///   `BTreeMap`, `BTreeSet`, `HashMap` and `HashSet`; `MutableCell` for
///   `Mutex`, `RwLock`, `RefCell`, `Cell` and `UnsafeCell`; `OnceCell` for
///   `OnceLock`, `OnceCell`, `LazyLock` and `LazyCell`; `Other` otherwise.
/// - panics: none.
///
/// # Adequacy
/// - hypothesis: L3 — the fixtures hold a vector, a set and a map behind each
///   cell kind, and accept a `String` behind a `LazyLock`.
/// - witness: `tests::ui_result_static`
#[spec(ensures: |output| !name.as_str().is_empty() || output == Standard::Other)]
fn standard_kind(name: Symbol) -> Standard
{
    match name.as_str() {
        "Vec" | "VecDeque" | "BinaryHeap" | "LinkedList" | "BTreeMap" | "BTreeSet" | "HashMap"
        | "HashSet" => Standard::Collection,
        "Mutex" | "RwLock" | "RefCell" | "Cell" | "UnsafeCell" => Standard::MutableCell,
        "OnceLock" | "OnceCell" | "LazyLock" | "LazyCell" => Standard::OnceCell,
        _ => Standard::Other,
    }
}

/// Whether a static's type holds computed results.
///
/// # Specification
/// - ensures: `Present` when `held` is an array of cells of the standard
///   library, when a walk of its components meets a collection reached through
///   a cell that a run can change, or when a set-once cell's value is a
///   collection through standard types that are no cell; `Absent(NoResults)`
///   otherwise. The walk reads the fields of each type that is not of the
///   standard library, with its arguments, the type arguments of each type of
///   the standard library, tuples and arrays; it stops at references, pointers,
///   parameters and opaque types.
/// - panics: none.
/// - executable: none — the predicate would repeat the walk the body makes.
///
/// # Termination
/// - reason: no recursion; the walk is a worklist over component types.
/// - measure: the number of distinct pairs of a component type and its reach
///   not yet visited.
/// - boundedness: a type has finitely many distinct component types, and each
///   is visited at most once for each of the two reaches.
/// - input recursion: none.
///
/// # Adequacy
/// - hypothesis: L3 — the fixtures refuse a `OnceLock` of a map, a `LazyLock`
///   of a map, a `Mutex` of a vector, a `RwLock` of a set, a `Mutex` of a local
///   type that owns a map and an array of `OnceLock`s, and accept a `OnceLock`
///   of a local type that owns a vector, a `LazyLock` of a `String`, an atomic
///   and a reference to a slice.
/// - witness: `tests::ui_result_static`
fn holds_results<'tcx>(
    cx: &LateContext<'tcx>,
    held: Ty<'tcx>,
) -> Maybe<(), holding_reading::Held>
{
    let tcx = cx.tcx;
    let typing_env = cx.typing_env();
    let kind_of = |component: Ty<'tcx>| {
        if let ty::Adt(definition, _) = *component.kind()
            && is_standard_crate(cx, definition.did().krate).0
        {
            Maybe::Present(standard_kind(tcx.item_name(definition.did())))
        }
        else {
            Maybe::Absent(())
        }
    };
    if let ty::Array(element, _) = *held.kind()
        && matches!(
            kind_of(element),
            Maybe::Present(Standard::MutableCell | Standard::OnceCell)
        )
    {
        return Maybe::Present(());
    }
    let mut pending = vec![(held, Reach::Plain)];
    let mut seen = HashSet::new();
    while let Some((next, reach)) = pending.pop() {
        let next = tcx
            .try_normalize_erasing_regions(typing_env, Unnormalized::new_wip(next))
            .unwrap_or(next);
        if !seen.insert((next, reach)) {
            continue;
        }
        #[expect(
            clippy::wildcard_enum_match_arm,
            reason = "`TyKind` is rustc's type kind, whose variants move with the pinned nightly; \
                      only ADTs, tuples and arrays hold owned components"
        )]
        match *next.kind() {
            ty::Adt(definition, args) => {
                let standard = kind_of(next);
                match (standard, reach) {
                    (Maybe::Present(Standard::Collection), Reach::Mutable) => {
                        return Maybe::Present(());
                    },
                    (Maybe::Present(Standard::Collection), Reach::Plain) => {},
                    (Maybe::Present(Standard::MutableCell), _) => {
                        pending.extend(args.types().map(|argument| (argument, Reach::Mutable)));
                    },
                    (Maybe::Present(Standard::OnceCell), _) => {
                        if args
                            .types()
                            .any(|value| set_once_collection(value, &kind_of).0)
                        {
                            return Maybe::Present(());
                        }
                        pending.extend(args.types().map(|argument| (argument, reach)));
                    },
                    (Maybe::Present(Standard::Other), _) => {
                        pending.extend(args.types().map(|argument| (argument, reach)));
                    },
                    (Maybe::Absent(()), _) => {
                        pending.extend(
                            definition
                                .all_fields()
                                .map(|field| (field.ty(tcx, args).skip_norm_wip(), reach)),
                        );
                    },
                }
            },
            ty::Tuple(elements) => pending.extend(elements.iter().map(|element| (element, reach))),
            ty::Array(element, _) | ty::Slice(element) => pending.push((element, reach)),
            _ => {},
        }
    }
    Maybe::Absent(holding_reading::Held::NoResults)
}

/// Whether a set-once cell's value is a collection, through types of the
/// standard library that are no cell.
///
/// # Specification
/// - ensures: answers affirmatively exactly when `value` is a collection, or a
///   tuple, an array, or a standard type that is no cell and no collection, one
///   of whose components answers affirmatively, as [`standard_kind`] reads
///   them.
/// - panics: none.
/// - executable: none — the predicate would repeat the walk the body makes.
///
/// # Termination
/// - reason: no recursion; the walk is a worklist over component types.
/// - measure: the number of components of `value` not yet visited.
/// - boundedness: a type has finitely many components through types of the
///   standard library, tuples and arrays.
/// - input recursion: none.
///
/// # Adequacy
/// - hypothesis: L3 — the fixtures refuse a `OnceLock` of a map and of an `Arc`
///   of a map, and accept a `OnceLock` of a local type.
/// - witness: `tests::ui_result_static`
fn set_once_collection<'tcx>(
    value: Ty<'tcx>,
    kind_of: &impl Fn(Ty<'tcx>) -> Maybe<Standard, ()>,
) -> Holds
{
    let mut pending = vec![value];
    let mut seen = HashSet::new();
    while let Some(next) = pending.pop() {
        if !seen.insert(next) {
            continue;
        }
        #[expect(
            clippy::wildcard_enum_match_arm,
            reason = "`TyKind` is rustc's type kind, whose variants move with the pinned nightly; \
                      only standard ADTs, tuples and arrays are read through"
        )]
        match *next.kind() {
            ty::Adt(_, args) => match kind_of(next) {
                Maybe::Present(Standard::Collection) => return Holds(true),
                Maybe::Present(Standard::Other) => pending.extend(args.types()),
                Maybe::Present(Standard::MutableCell | Standard::OnceCell) | Maybe::Absent(()) => {
                },
            },
            ty::Tuple(elements) => pending.extend(elements.iter()),
            ty::Array(element, _) => pending.push(element),
            _ => {},
        }
    }
    Holds(false)
}

/// Whether a crate is one of the standard library's.
///
/// # Specification
/// - ensures: answers affirmatively exactly when the crate's name is `std`,
///   `core` or `alloc`.
/// - panics: none.
///
/// # Adequacy
/// - hypothesis: L3 — the fixtures read an `Arc` and an atomic of the standard
///   library by their arguments.
/// - witness: `tests::ui_result_static`
#[spec(ensures: |output| output.0 == matches!(cx.tcx.crate_name(krate).as_str(), "std" | "core" | "alloc"))]
fn is_standard_crate(
    cx: &LateContext<'_>,
    krate: rustc_span::def_id::CrateNum,
) -> Holds
{
    Holds(matches!(
        cx.tcx.crate_name(krate).as_str(),
        "std" | "core" | "alloc"
    ))
}
