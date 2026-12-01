//! The shared reading of the cost-shape lints: where an operation repeats,
//! what its receiver is read from, and which standard method a call resolves
//! to.
//!
//! A standard-library operation's cost depends on its receiver's type and on
//! how often it runs against the same receiver. A linear search is cheap once
//! and quadratic when a loop repeats it over a collection that outlives the
//! loop; shifting a vector's front is one move of its tail once and a
//! quadratic queue when a loop drains it.
//!
//! Every pass takes the one [`Machinery`]. Its [`repetition`] reads where an
//! operation repeats: a loop or a per-element closure in its body, or, in a
//! crate that `repeated_call_crates` names, the body itself when a loop, a
//! role or a repeated caller reaches it ([`crate::repetition`]). A lint
//! follows a call only through this machinery.
//!
//! # Items
//!
//! Nine lints refuse a shape whose cost is wrong for its receiver:
//!
//! - [`linear_search_in_loop`]: a slice, `Vec` or `VecDeque` searched linearly
//!   once per pass of a loop over a collection that outlives it;
//! - [`front_shift_in_loop`]: a `Vec`'s or `String`'s front removed or inserted
//!   once per pass of such a loop;
//! - [`reverse_after_build`]: a vector reversed right after it is built from a
//!   source that reads backward;
//! - [`retain_after_clone`]: a collection cloned whole into a binding whose
//!   first use is `retain`;
//! - [`count_against_constant`]: an iterator counted to its end only to compare
//!   the count with a constant;
//! - [`collect_read_once`]: a vector collected from an iterator only to be read
//!   once;
//! - [`bucket_per_key`]: a map that allocates a growable bucket for each key
//!   and only ever searches a bucket for one entry;
//! - [`allocation_in_repeated_body`]: an allocation made on every pass of a
//!   repetition and dropped before the next pass;
//! - [`clone_in_loop`]: a deep copy of an owned value, made on every pass of a
//!   repetition, that the pass drops or that repeats a value the pass does not
//!   change.
//!
//! Each lint is type-directed: the receiver's type decides whether the shape
//! is a hazard, and the cheap receivers — arrays, sets and maps for a search,
//! exact-size iterators, `VecDeque`'s front — are excepted by type, never by
//! name. Each takes only what Clippy misses and names the Clippy lint beside
//! it. Each is `deny` by default: a consumer whose crate has sites `expect`s
//! the lint on that crate's root with the count, and the sites are rewritten
//! as their own work.
//!
//! The set is the census's: a candidate is linted where the workspaces that
//! load this library have sites a cheaper shape would serve. `nth` repeated in
//! a loop has none — every site indexes by a constant, reads a random-access
//! iterator or walks one node's children by arity — and gains a lint when such
//! a site appears.
//!
//! # Boundaries
//!
//! Specification clauses are not inspected. A clause states a relation and
//! runs only under enforcement; its cost is
//! [`spec_clause_traversal`](crate::clause_cost::SPEC_CLAUSE_TRAVERSAL)'s to
//! police, and a clause that searches a list per element is the relation's
//! plainest statement.
//!
//! A repetition is a `loop`, `while` or `for` body, or a closure handed to a
//! method of an iterator or a standard container, which calls it once per
//! element. A closure handed anywhere else, such as `Option::map`, runs once
//! and is read through. A `for` loop or iterator chain over an array runs a
//! number of times its type fixes, so it multiplies the cost by a constant and
//! is read through as well.
//!
//! A loop the operation leaves is read through too: an operation inside a
//! `return` or a `break`, or followed in its own block by an unconditional
//! `return` or a `break` out of the loop with no `continue` between, runs at
//! most once each time the loop is entered.
//!
//! The receiver is followed through fields, indexing, dereferences, borrows and
//! accessors that return a reference to the place it is rooted at. A local
//! bound outside the repetition is read again on every pass; one bound inside
//! is a fresh value each pass. A constant or static item has a length fixed
//! when the program is built, and a computed value is rebuilt each pass, so
//! neither makes the repeated read grow with the loop.
//!
//! [`linear_search_in_loop`]: crate::linear_search::LINEAR_SEARCH_IN_LOOP
//! [`front_shift_in_loop`]: crate::front_shift::FRONT_SHIFT_IN_LOOP
//! [`reverse_after_build`]: crate::reverse_after_build::REVERSE_AFTER_BUILD
//! [`retain_after_clone`]: crate::retain_after_clone::RETAIN_AFTER_CLONE
//! [`count_against_constant`]: crate::count_comparison::COUNT_AGAINST_CONSTANT
//! [`collect_read_once`]: crate::collect_read_once::COLLECT_READ_ONCE
//! [`bucket_per_key`]: crate::bucket_per_key::BUCKET_PER_KEY
//! [`allocation_in_repeated_body`]: crate::allocation_in_repeated_body::ALLOCATION_IN_REPEATED_BODY
//! [`clone_in_loop`]: crate::clone_in_loop::CLONE_IN_LOOP

use alloc::sync::Arc;
use core::ops::ControlFlow;
use std::collections::HashSet;

use anodized::spec;
use clippy_utils::consts::ConstEvalCtxt;
use clippy_utils::higher;
use clippy_utils::visitors::for_each_expr_without_closures;
use quenchant_shape::shape::Maybe;
use rustc_errors::Diag;
use rustc_hir::Block;
use rustc_hir::Expr;
use rustc_hir::ExprKind;
use rustc_hir::HirId;
use rustc_hir::HirIdSet;
use rustc_hir::LoopSource;
use rustc_hir::MatchSource;
use rustc_hir::Node;
use rustc_hir::PatKind;
use rustc_hir::StmtKind;
use rustc_hir::UnOp;
use rustc_hir::def::DefKind;
use rustc_hir::def::Res;
use rustc_hir::def_id::DefId;
use rustc_hir_typeck::expr_use_visitor::Delegate;
use rustc_hir_typeck::expr_use_visitor::ExprUseVisitor;
use rustc_hir_typeck::expr_use_visitor::PlaceBase;
use rustc_hir_typeck::expr_use_visitor::PlaceWithHirId;
use rustc_lint::LateContext;
use rustc_middle::mir::FakeReadCause;
use rustc_middle::ty;
use rustc_middle::ty::Ty;
use rustc_middle::ty::TyCtxt;
use rustc_middle::ty::TypingEnv;
use rustc_middle::ty::Unnormalized;
use rustc_span::Symbol;
use rustc_span::sym;

use crate::clause_cost::ClauseRegions;
use crate::clause_cost::Enclosure;
use crate::repetition::Followed;
use crate::repetition::Repeater;
use crate::repetition::Repetitions;
use crate::semantic::FollowsCalls;
use crate::walk_summary::container;
use crate::walk_summary::iterator;
use crate::walk_summary::standard_name;

/// Whether a cost-shape pass inspects an expression.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Inspection
{
    /// The expression is authored code outside every specification clause.
    Inspected,
    /// The expression comes from a macro expansion or sits inside an
    /// authored `spec` attribute.
    Skipped,
}

/// Decide whether a cost-shape pass inspects an expression.
///
/// # Specification
/// - ensures: `Skipped` exactly when `expr`'s span comes from a macro expansion
///   or lies inside a `spec` attribute `regions` recorded.
/// - panics: none.
/// - executable: none — the region map sits behind a lock the predicate would
///   take a second time.
///
/// # Adequacy
/// - hypothesis: L3 — the fixtures state a refused form inside a `spec` clause
///   beside the same form in a body; only the body is reported.
/// - witness: `tests::ui_cost_shape`
pub fn inspection(
    regions: &ClauseRegions,
    expr: &Expr<'_>,
) -> Inspection
{
    if expr.span.from_expansion() || regions.encloses(expr.span) == Enclosure::Inside {
        Inspection::Skipped
    }
    else {
        Inspection::Inspected
    }
}

/// The one machinery every cost-shape pass takes: the clause regions it skips
/// and the table of the functions that repeat.
#[derive(Clone)]
pub struct Machinery
{
    /// The authored `spec` attribute ranges, whose clauses are not inspected.
    pub regions: ClauseRegions,
    /// The functions of the crate that a loop, a role or a repeated caller
    /// reaches.
    pub repetitions: Repetitions,
}

impl Machinery
{
    /// The machinery over the ranges the pre-expansion clause collector
    /// records, with a table that the first question computes in a crate
    /// that `followed` names.
    ///
    /// # Specification
    /// trivial.
    #[must_use]
    pub fn new(
        regions: ClauseRegions,
        followed: Arc<Followed>,
    ) -> Self
    {
        Self {
            regions,
            repetitions: Repetitions::new(followed),
        }
    }

    /// Whether the crate under the lint is one whose repetitions the
    /// machinery follows over calls ([`Followed::follows`]).
    ///
    /// # Specification
    /// trivial.
    #[must_use]
    pub fn follows(
        &self,
        tcx: TyCtxt<'_>,
    ) -> FollowsCalls
    {
        self.repetitions.followed().follows(tcx)
    }
}

quenchant_shape::reason_enum! {
    /// An operation can run against its receiver a number of times that does
    /// not grow with a loop.
    pub mod repetition_reading {
        /// Why the operation is not repeated against one receiver.
        #[derive(Clone, Copy, Debug, Eq, PartialEq)]
        pub enum Unrepeated {
            /// No loop or per-element closure encloses the operation in its
            /// body.
            Straight,
            /// Every enclosing repetition walks an array or a range with
            /// constant bounds, so its trip count is fixed when the program is
            /// built.
            FixedTrip,
            /// The receiver is bound inside the innermost repetition: each pass
            /// reads a value of its own.
            BoundInside,
            /// The receiver is a constant or static item, its length fixed when
            /// the program is built.
            Constant,
            /// The receiver is computed where it is used rather than read from
            /// a place, so each pass rebuilds it.
            Temporary,
            /// An unconditional `return`, or a `break` out of the loop, follows
            /// the operation in its own block or encloses it: each entry into
            /// the loop runs the operation at most once.
            Exits,
            /// The operation only builds the error that a `?` returns at once.
            /// It runs on an error path, which leaves the body and the
            /// repetition of the body.
            Fails,
            /// The receiver is a parameter of a function that a loop or a
            /// caller repeats: each call can hand it a different value.
            Argument,
        }
    }
}

quenchant_shape::reason_enum! {
    /// A receiver can be read from no local binding.
    pub mod root_reading {
        /// Why the receiver has no local root.
        #[derive(Clone, Copy, Debug, Eq, PartialEq)]
        pub enum Unrooted {
            /// The place is a constant or static item.
            Constant,
            /// The receiver is a computed value, not a place.
            Temporary,
        }
    }
}

quenchant_shape::reason_enum! {
    /// A closure can be called by its callee a number of times no element
    /// count decides.
    mod closure_reading {
        /// Why the closure is not called once per element.
        #[derive(Clone, Copy, Debug, Eq, PartialEq)]
        pub enum NotPerElement {
            /// The closure is not an argument of a method of an iterator or a
            /// standard container: `Option::map` calls it once.
            CalledOnce,
        }
    }
}

quenchant_shape::reason_enum! {
    /// A call can resolve to something other than a standard-library method
    /// the cost-shape lints price.
    pub mod method_reading {
        /// Why the call names no priced method.
        #[derive(Clone, Copy, Debug, Eq, PartialEq)]
        pub enum Unpriced {
            /// The call resolves to no method definition.
            Unresolved,
            /// The method belongs to a type or trait the lints do not price.
            OtherOwner,
        }
    }
}

/// The standard-library owner of a method the cost-shape lints price.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Owner
{
    /// An inherent method of `[T]`, reached by `Vec`'s and arrays' deref too.
    Slice,
    /// An inherent method of `Vec<T>`.
    Vec,
    /// An inherent method of `VecDeque<T>`.
    VecDeque,
    /// An inherent method of `String`.
    String,
    /// A method of the `Iterator` trait.
    Iterator,
}

/// A priced method: its owner and its name.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Method
{
    /// The type or trait the method is defined on.
    pub owner: Owner,
    /// The method's name.
    pub name: Symbol,
}

/// The priced standard-library method a method call resolves to.
///
/// # Specification
/// - ensures: `Present` with [`Owner::Iterator`] when the call resolves to a
///   method of the standard `Iterator` trait, and with the matching inherent
///   owner when it resolves to an inherent method of a slice, `Vec`, `VecDeque`
///   or `String`; the name is the resolved method's own.
/// - ensures: `Absent(Unresolved)` when the call has no resolved definition;
///   `Absent(OtherOwner)` for every other method, including a crate's own
///   method of the same name.
/// - panics: none.
///
/// # Adequacy
/// - hypothesis: L3 — each lint's accepted fixture calls a same-named method of
///   a local type and of a standard type the lint does not price, beside the
///   refused standard form.
/// - witness: `tests::ui_cost_shape`
#[spec(ensures: |output| match output {
    Maybe::Present(method) => cx.typeck_results().type_dependent_def_id(call.hir_id).is_some_and(|def_id| cx.tcx.item_name(def_id) == method.name),
    Maybe::Absent(_) => true,
})]
pub fn std_method(
    cx: &LateContext<'_>,
    call: &Expr<'_>,
) -> Maybe<Method, method_reading::Unpriced>
{
    let Some(def_id) = cx.typeck_results().type_dependent_def_id(call.hir_id)
    else {
        return Maybe::Absent(method_reading::Unpriced::Unresolved);
    };
    let name = cx.tcx.item_name(def_id);
    if cx
        .tcx
        .trait_of_assoc(def_id)
        .is_some_and(|owner| cx.tcx.is_diagnostic_item(sym::Iterator, owner))
    {
        return Maybe::Present(Method {
            owner: Owner::Iterator,
            name,
        });
    }
    let Some(implementation) = cx.tcx.inherent_impl_of_assoc(def_id)
    else {
        return Maybe::Absent(method_reading::Unpriced::OtherOwner);
    };
    let owner = cx
        .tcx
        .type_of(implementation)
        .instantiate_identity()
        .skip_norm_wip();
    #[expect(
        clippy::wildcard_enum_match_arm,
        reason = "`TyKind` is rustc's type kind, whose variants move with the pinned nightly; \
                  only a slice or a standard ADT owns a priced method"
    )]
    let owner = match *owner.kind() {
        ty::Slice(_) => Owner::Slice,
        ty::Adt(definition, _) => match standard_name(cx.tcx, definition.did()) {
            Maybe::Present(owner) => match owner.as_str() {
                "Vec" => Owner::Vec,
                "VecDeque" => Owner::VecDeque,
                "String" => Owner::String,
                _ => return Maybe::Absent(method_reading::Unpriced::OtherOwner),
            },
            Maybe::Absent(_) => return Maybe::Absent(method_reading::Unpriced::OtherOwner),
        },
        _ => return Maybe::Absent(method_reading::Unpriced::OtherOwner),
    };
    Maybe::Present(Method { owner, name })
}

/// What repeats an operation.
#[derive(Clone, Copy, Debug)]
pub enum Repetition<'tcx>
{
    /// A loop, or a closure called once per element, inside the operation's
    /// own body.
    Local(&'tcx Expr<'tcx>),
    /// The value of the operation's function body, which a loop, a role or a
    /// repeated caller outside it repeats.
    Body(&'tcx Expr<'tcx>, Repeater),
}

impl<'tcx> Repetition<'tcx>
{
    /// The expression whose pass the operation's value lives in.
    ///
    /// # Specification
    /// trivial.
    #[must_use]
    pub const fn scope(self) -> &'tcx Expr<'tcx>
    {
        match self {
            Self::Local(scope) | Self::Body(scope, _) => scope,
        }
    }

    /// Add to a refusal the note that names what repeats the operation.
    ///
    /// # Specification
    /// - ensures: a note at the loop or closure for a local repetition, at the
    ///   caller's call for a loop or a repeated caller, and a note that names
    ///   the trait method for a role.
    /// - panics: none.
    /// - executable: none — the outcome is a diagnostic that rustc emits.
    ///
    /// # Adequacy
    /// - hypothesis: L3 — the fixtures' refusals print each note.
    /// - witness: `tests::ui_cost_shape`
    pub fn note(
        self,
        tcx: TyCtxt<'_>,
        diagnostic: &mut Diag<'_>,
    )
    {
        match self {
            Self::Local(scope) => {
                diagnostic.span_note(scope.span, "the loop that repeats it");
            },
            Self::Body(_, Repeater::Loop(call)) => {
                diagnostic.span_note(call, "a loop makes this call of the function that holds it");
            },
            Self::Body(_, Repeater::Caller(call)) => {
                diagnostic.span_note(
                    call,
                    "a function that repeats makes this call of the function that holds it",
                );
            },
            Self::Body(_, Repeater::Role(method)) => {
                diagnostic.note(format!(
                    "the function that holds it implements `{}`, which an iteration calls once \
                     for each element",
                    tcx.def_path_str(method)
                ));
            },
        }
    }
}

/// Whether a repetition's trip count is fixed by its iterated expression.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Trip
{
    /// The repetition walks an array or a range with constant bounds.
    Fixed,
    /// The repetition walks something whose length is known only when it runs.
    Open,
}

/// Where a local binding sits relative to a repetition.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Binding
{
    /// The binding is introduced inside the repetition.
    Inside,
    /// The binding outlives the repetition.
    Outside,
}

/// The repetition that reads `receiver` again on every pass of `operation`.
///
/// # Specification
/// - ensures: `Present` with the repetition of `operation` ([`repetition`])
///   when [`reread`] answers `Present` for `receiver` under it; `Absent` with
///   the first reason otherwise.
/// - provides: the repeated-read decision of [`linear_search_in_loop`] and
///   [`front_shift_in_loop`].
/// - panics: none.
/// - executable: none — the outcome is [`repetition`] and [`reread`], which a
///   predicate could only repeat.
///
/// # Adequacy
/// - hypothesis: L3 — each repeated-read lint's fixtures refuse a `for`, a
///   `while` and a per-element closure over an outliving receiver, and accept
///   the same operation outside any loop, inside a loop over an array, on a
///   receiver bound inside the loop, on a constant and on a computed value. The
///   repeated-body fixtures refuse a search of `self` in `Iterator::next` and
///   accept one of a parameter of a function that a loop calls.
/// - witness: `tests::ui_cost_shape`
///
/// [`linear_search_in_loop`]: crate::linear_search::LINEAR_SEARCH_IN_LOOP
/// [`front_shift_in_loop`]: crate::front_shift::FRONT_SHIFT_IN_LOOP
pub fn repeated_read<'tcx>(
    cx: &LateContext<'tcx>,
    machinery: &Machinery,
    operation: &Expr<'tcx>,
    receiver: &'tcx Expr<'tcx>,
) -> Maybe<Repetition<'tcx>, repetition_reading::Unrepeated>
{
    let found = match repetition(cx, machinery, operation) {
        Maybe::Present(found) => found,
        Maybe::Absent(reason) => return Maybe::Absent(reason),
    };
    match reread(cx, found, receiver) {
        Maybe::Present(_) => Maybe::Present(found),
        Maybe::Absent(reason) => Maybe::Absent(reason),
    }
}

/// The local that a repetition reads again on every pass through `receiver`.
///
/// # Specification
/// - ensures: `Present` with the local that `receiver` is rooted at, when it is
///   bound outside `found`'s scope: for a local repetition, any such local; for
///   a function that a role repeats, its receiver `self`.
/// - ensures: `Absent(Argument)` for a parameter of a function that a loop or a
///   caller repeats, or for a parameter other than `self` of one that a role
///   repeats; otherwise `Absent(BoundInside)`, `Absent(Constant)` or
///   `Absent(Temporary)` from the receiver's root.
/// - provides: the receiver test of [`repeated_read`] and of the copy of an
///   unchanged value that [`clone_in_loop`] refuses.
/// - panics: none.
/// - executable: none — the outcome is the compiler's resolution and the HIR
///   parents, which a predicate could only read again.
///
/// # Adequacy
/// - hypothesis: L3 — the fixtures read a receiver bound outside a loop, inside
///   it, a constant, a computed value, `self` in `Iterator::next` and a
///   parameter of a function that a loop calls.
/// - witness: `tests::ui_cost_shape`
///
/// [`clone_in_loop`]: crate::clone_in_loop::CLONE_IN_LOOP
pub fn reread<'tcx>(
    cx: &LateContext<'tcx>,
    found: Repetition<'tcx>,
    receiver: &'tcx Expr<'tcx>,
) -> Maybe<HirId, repetition_reading::Unrepeated>
{
    let local = match place_root(cx, receiver) {
        Maybe::Present(local) => local,
        Maybe::Absent(root_reading::Unrooted::Constant) => {
            return Maybe::Absent(repetition_reading::Unrepeated::Constant);
        },
        Maybe::Absent(root_reading::Unrooted::Temporary) => {
            return Maybe::Absent(repetition_reading::Unrepeated::Temporary);
        },
    };
    if binding(cx, local, found.scope()) == Binding::Inside {
        return Maybe::Absent(repetition_reading::Unrepeated::BoundInside);
    }
    match found {
        Repetition::Local(_) => Maybe::Present(local),
        Repetition::Body(_, Repeater::Role(_))
            if receiver_parameter(cx, local) == Receiver::SelfParameter =>
        {
            Maybe::Present(local)
        },
        Repetition::Body(..) => Maybe::Absent(repetition_reading::Unrepeated::Argument),
    }
}

/// Whether a local is the receiver `self` of the method that holds it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Receiver
{
    /// The local is the method's `self` parameter.
    SelfParameter,
    /// The local is some other binding.
    Other,
}

/// Decide whether a local is the `self` parameter of its method.
///
/// # Specification
/// - ensures: `SelfParameter` exactly when the item that owns `local` is a
///   method and `local` is the pattern of its first parameter.
/// - panics: none.
/// - executable: none — the outcome is the compiler's association table and the
///   body's parameters, which a predicate could only read again.
///
/// # Adequacy
/// - hypothesis: L3 — the fixtures search `self` and a second parameter in an
///   implementation of `Iterator::next`.
/// - witness: `tests::ui_cost_shape`
fn receiver_parameter(
    cx: &LateContext<'_>,
    local: HirId,
) -> Receiver
{
    let function = local.owner.def_id;
    let method = cx
        .tcx
        .opt_associated_item(function.to_def_id())
        .is_some_and(|item| item.is_method());
    let first = cx
        .tcx
        .hir_maybe_body_owned_by(function)
        .and_then(|body| body.params.first())
        .is_some_and(|parameter| parameter.pat.hir_id == local);
    if method && first {
        Receiver::SelfParameter
    }
    else {
        Receiver::Other
    }
}

/// What repeats `operation`: a repetition of its own body, else its function.
///
/// # Specification
/// - ensures: `Present(Local)` with [`local_repetition`]'s scope when it
///   answers `Present`; `Absent(Fails)` when it answers `Absent(Fails)`;
///   otherwise `Present(Body)` with the value of the body of the item that owns
///   `operation` when the machinery's table holds that item
///   ([`Repetitions::of`]); otherwise `Absent` with [`local_repetition`]'s
///   reason.
/// - provides: the one reading of repetition that every cost-shape lint takes.
/// - panics: none.
/// - executable: none — the outcome is the HIR walk and the crate's table,
///   which a predicate could only repeat.
///
/// # Adequacy
/// - hypothesis: L3 — the fixtures place operations in each loop form, and in
///   functions that a loop, a repeated caller or a role repeats, and accept a
///   string that such a function makes for the error that a `?` returns.
/// - witness: `tests::ui_cost_shape`
pub fn repetition<'tcx>(
    cx: &LateContext<'tcx>,
    machinery: &Machinery,
    operation: &Expr<'tcx>,
) -> Maybe<Repetition<'tcx>, repetition_reading::Unrepeated>
{
    let reason = match local_repetition(cx, operation) {
        Maybe::Present(scope) => return Maybe::Present(Repetition::Local(scope)),
        Maybe::Absent(repetition_reading::Unrepeated::Fails) => {
            return Maybe::Absent(repetition_reading::Unrepeated::Fails);
        },
        Maybe::Absent(reason) => reason,
    };
    let function = operation.hir_id.owner.def_id;
    match (
        machinery.repetitions.of(cx.tcx, function),
        cx.tcx.hir_maybe_body_owned_by(function),
    ) {
        (Maybe::Present(repeater), Some(body)) => {
            Maybe::Present(Repetition::Body(body.value, repeater))
        },
        (Maybe::Present(_) | Maybe::Absent(_), _) => Maybe::Absent(reason),
    }
}

/// The innermost open-trip repetition enclosing `operation` within its body.
///
/// # Specification
/// - ensures: `Present` with the innermost `loop`, `while` or `for` expression,
///   or per-element closure, enclosing `operation` before the item that owns
///   its body, skipping those whose trip count is fixed and those the operation
///   leaves ([`exit_after`]): a `return` leaves every loop up to the closure or
///   item that owns it, a `break` every loop up to its target.
/// - ensures: `Absent(Fails)` when no open repetition remains and the operation
///   sits in a closure that only builds the error a `?` returns
///   ([`error_path`]); else `Absent(Exits)` when a loop was skipped because the
///   operation leaves it and no open repetition remains; `Absent(FixedTrip)`
///   when every enclosing repetition has a fixed trip count; `Absent(Straight)`
///   when none encloses `operation`.
/// - panics: none.
///
/// # Adequacy
/// - hypothesis: L3 — the fixtures place operations in each loop form, in a
///   closure handed to an iterator adapter, in a closure handed to
///   `Option::map`, inside a loop over an array nested in an open loop, in a
///   `for` loop's iterated expression, inside a `return` in a loop, and in a
///   block a `return` or a `break` closes.
/// - witness: `tests::ui_cost_shape`
#[spec(ensures: |output| match output {
    Maybe::Present(scope) => matches!(scope.kind, ExprKind::Loop(..) | ExprKind::Closure(..)),
    Maybe::Absent(reason) => matches!(reason, repetition_reading::Unrepeated::Straight | repetition_reading::Unrepeated::FixedTrip | repetition_reading::Unrepeated::Exits | repetition_reading::Unrepeated::Fails),
})]
fn local_repetition<'tcx>(
    cx: &LateContext<'tcx>,
    operation: &Expr<'tcx>,
) -> Maybe<&'tcx Expr<'tcx>, repetition_reading::Unrepeated>
{
    let mut fixed = Trip::Open;
    let mut leaving = Leaving::Stays;
    let mut left = false;
    let mut fails = false;
    let mut child = operation.hir_id;
    for (parent_id, node) in cx.tcx.hir_parent_iter(operation.hir_id) {
        #[expect(
            clippy::wildcard_enum_match_arm,
            reason = "`Node` and `ExprKind` are rustc's, their variants moving with the pinned \
                      nightly; only a loop or a closure repeats, only a block, a `return` or a \
                      `break` leaves, and only an item ends the body"
        )]
        match node {
            Node::Block(block) => {
                if leaving == Leaving::Breaks(parent_id) {
                    leaving = Leaving::Stays;
                }
                if leaving == Leaving::Stays {
                    leaving = exit_after(block, child);
                }
            },
            Node::Expr(parent) => {
                let trip = match parent.kind {
                    ExprKind::Ret(_) => {
                        leaving = Leaving::Returns;
                        child = parent_id;
                        continue;
                    },
                    ExprKind::Break(destination, _) => {
                        if let (Leaving::Stays, Ok(target)) = (leaving, destination.target_id) {
                            leaving = Leaving::Breaks(target);
                        }
                        child = parent_id;
                        continue;
                    },
                    ExprKind::Loop(..) if leaving != Leaving::Stays => {
                        left = true;
                        if leaving == Leaving::Breaks(parent_id) {
                            leaving = Leaving::Stays;
                        }
                        child = parent_id;
                        continue;
                    },
                    ExprKind::Loop(_, _, LoopSource::ForLoop, _) => for_loop_trip(cx, parent),
                    ExprKind::Loop(..) => Trip::Open,
                    ExprKind::Closure(_) => {
                        leaving = Leaving::Stays;
                        match per_element_trip(cx, parent) {
                            Maybe::Present(trip) => trip,
                            Maybe::Absent(closure_reading::NotPerElement::CalledOnce) => {
                                if error_path(cx, parent) == Path::Leaves {
                                    leaving = Leaving::Returns;
                                    fails = true;
                                }
                                child = parent_id;
                                continue;
                            },
                        }
                    },
                    _ => {
                        if leaving == Leaving::Breaks(parent_id) {
                            leaving = Leaving::Stays;
                        }
                        child = parent_id;
                        continue;
                    },
                };
                match trip {
                    Trip::Open => return Maybe::Present(parent),
                    Trip::Fixed => fixed = Trip::Fixed,
                }
            },
            Node::Item(_) | Node::ImplItem(_) | Node::TraitItem(_) | Node::ForeignItem(_) => break,
            _ => {},
        }
        child = parent_id;
    }
    Maybe::Absent(match (fails, left, fixed) {
        (true, ..) => repetition_reading::Unrepeated::Fails,
        (false, true, _) => repetition_reading::Unrepeated::Exits,
        (false, false, Trip::Fixed) => repetition_reading::Unrepeated::FixedTrip,
        (false, false, Trip::Open) => repetition_reading::Unrepeated::Straight,
    })
}

/// What an operation's enclosing code does after it, as far as loops go.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Leaving
{
    /// Nothing unconditional leaves a loop after the operation.
    Stays,
    /// A `return` follows or encloses it: every loop of the body is left.
    Returns,
    /// A `break` follows or encloses it: every loop up to the one with this id
    /// is left.
    Breaks(HirId),
}

/// Classify the statements of a block that follow one of its children.
///
/// # Specification
/// - ensures: `Returns` when a statement after the one with id `child`, or the
///   block's tail when `child` is a statement, is a `return`; `Breaks` with the
///   target when it is a `break` with a resolved target; `Stays` otherwise, a
///   nested or conditional exit included, and whenever the child statement or a
///   statement between it and the exit holds a `continue`, which repeats the
///   pass without reaching the exit.
/// - panics: none.
/// - executable: none — the predicate would repeat the statement scan the body
///   makes.
///
/// # Adequacy
/// - hypothesis: L3 — the fixtures accept a search followed by a `return` in
///   its block, and refuse one followed by a conditional `return` and one whose
///   `continue` skips the `return` after it.
/// - witness: `tests::ui_cost_shape`
fn exit_after(
    block: &Block<'_>,
    child: HirId,
) -> Leaving
{
    let Some(position) = block
        .stmts
        .iter()
        .position(|statement| statement.hir_id == child)
    else {
        return Leaving::Stays;
    };
    let continues = |expr: &Expr<'_>| {
        for_each_expr_without_closures(expr, |inner| {
            if matches!(inner.kind, ExprKind::Continue(_)) {
                ControlFlow::Break(())
            }
            else {
                ControlFlow::Continue(())
            }
        })
        .is_some()
    };
    let from_child = block
        .stmts
        .get(position ..)
        .unwrap_or_default()
        .iter()
        .filter_map(|statement| match statement.kind {
            StmtKind::Expr(expr) | StmtKind::Semi(expr) => Some(expr),
            StmtKind::Let(binding) => binding.init,
            StmtKind::Item(_) => None,
        })
        .chain(block.expr);
    for expr in from_child {
        #[expect(
            clippy::wildcard_enum_match_arm,
            reason = "`ExprKind` is rustc's, its variants moving with the pinned nightly; only a \
                      `return` or a `break` leaves unconditionally"
        )]
        match expr.kind {
            ExprKind::Ret(_) => return Leaving::Returns,
            ExprKind::Break(destination, _) => {
                return destination
                    .target_id
                    .map_or(Leaving::Stays, Leaving::Breaks);
            },
            _ => {
                if continues(expr) {
                    return Leaving::Stays;
                }
            },
        }
    }
    Leaving::Stays
}

/// The trip count of a desugared `for` loop.
///
/// # Specification
/// - requires: `body` is the `loop` expression of a desugared `for`.
/// - ensures: `Fixed` when the iterated expression walks an array or a range
///   with constant bounds ([`iteration_trip`]); `Open` otherwise, including
///   when the desugaring is not recognized.
/// - panics: none.
/// - executable: none — the predicate would repeat the parent lookup and the
///   trip query the body makes.
///
/// # Adequacy
/// - hypothesis: L3 — the fixtures accept a search inside a `for` over an array
///   and refuse it inside a `for` over a vector.
/// - witness: `tests::ui_cost_shape`
fn for_loop_trip<'tcx>(
    cx: &LateContext<'tcx>,
    body: &Expr<'tcx>,
) -> Trip
{
    let mut parents = cx.tcx.hir_parent_iter(body.hir_id);
    let _arm = parents.next();
    if let Some((_, Node::Expr(desugared))) = parents.next()
        && let ExprKind::Match(into_iter, _, MatchSource::ForLoopDesugar) = desugared.kind
        && let ExprKind::Call(_, &[ref iterated]) = into_iter.kind
    {
        return iteration_trip(cx, iterated);
    }
    Trip::Open
}

/// The trip count of a closure, when a method calls it once per element.
///
/// # Specification
/// - ensures: `Present` when `closure` is an argument of a method call whose
///   receiver, after references, is an iterator or a standard container; the
///   trip is `Fixed` when that receiver chain walks an array or a range with
///   constant bounds, `Open` otherwise.
/// - ensures: `Absent(CalledOnce)` when the closure is handed to anything else,
///   which may call it once.
/// - panics: none.
/// - executable: none — the predicate would repeat the parent lookup and the
///   trait query the body makes.
///
/// # Adequacy
/// - hypothesis: L3 — the fixtures refuse a search inside a closure handed to
///   `Iterator::filter` and to `Vec::retain`, and accept one inside a closure
///   handed to `Option::map`.
/// - witness: `tests::ui_cost_shape`
fn per_element_trip<'tcx>(
    cx: &LateContext<'tcx>,
    closure: &Expr<'tcx>,
) -> Maybe<Trip, closure_reading::NotPerElement>
{
    let Node::Expr(call) = cx.tcx.parent_hir_node(closure.hir_id)
    else {
        return Maybe::Absent(closure_reading::NotPerElement::CalledOnce);
    };
    let ExprKind::MethodCall(_, receiver, arguments, _) = call.kind
    else {
        return Maybe::Absent(closure_reading::NotPerElement::CalledOnce);
    };
    if !arguments
        .iter()
        .any(|argument| argument.hir_id == closure.hir_id)
    {
        return Maybe::Absent(closure_reading::NotPerElement::CalledOnce);
    }
    let held = cx.typeck_results().expr_ty_adjusted(receiver).peel_refs();
    if matches!(iterator(cx.tcx, cx.typing_env(), held), Maybe::Present(()))
        || matches!(container(cx.tcx, held), Maybe::Present(_))
    {
        Maybe::Present(iteration_trip(cx, receiver))
    }
    else {
        Maybe::Absent(closure_reading::NotPerElement::CalledOnce)
    }
}

/// Whether a closure runs only on a path that leaves the enclosing body.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Path
{
    /// The closure builds the error that a `?` or the function returns at
    /// once.
    Leaves,
    /// It may run on a path that stays.
    Stays,
}

/// Whether a method only builds the error arm of its result.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ErrorArm
{
    /// `Result::map_err` or `Option::ok_or_else`: its closure runs only to
    /// build the error.
    Builds,
    /// Any other method.
    Other,
}

/// Decide whether a method only builds the error arm of its result.
///
/// # Specification
/// - ensures: `Builds` exactly when `method` is `Result::map_err` or
///   `Option::ok_or_else`; `Other` otherwise.
/// - provides: the error path of [`local_repetition`] and the error arm that
///   [`Returns::fresh`] does not follow.
/// - panics: none.
/// - executable: none — the outcome is the compiler's definition table.
///
/// # Adequacy
/// - hypothesis: L3 — the fixtures accept a string made inside `map_err` before
///   a `?` in a loop, and a call in a loop of a function that returns the
///   result of `map_err`.
/// - witness: `tests::ui_cost_shape`
///
/// [`Returns::fresh`]: crate::allocation_free_region::Returns::fresh
pub fn error_arm(
    tcx: TyCtxt<'_>,
    method: DefId,
) -> ErrorArm
{
    let named = tcx
        .inherent_impl_of_assoc(method)
        .and_then(|owner| {
            let held = tcx.type_of(owner).instantiate_identity().skip_norm_wip();
            tcx.get_diagnostic_name(held.ty_adt_def()?.did())
        })
        .is_some_and(|owner| {
            matches!(
                (owner.as_str(), tcx.item_name(method).as_str()),
                ("Result", "map_err") | ("Option", "ok_or_else")
            )
        });
    if named {
        ErrorArm::Builds
    }
    else {
        ErrorArm::Other
    }
}

/// Decide whether a closure only builds the error that a `?` or the function
/// returns.
///
/// # Specification
/// - ensures: `Leaves` exactly when `closure` is the argument of a call that
///   [`error_arm`] answers `Builds` for, and that call is the operand of a `?`,
///   or the value of a `return` or of the body's tail through blocks alone;
///   `Stays` otherwise.
/// - panics: none.
/// - executable: none — the outcome is a walk up the HIR parents and the
///   compiler's method resolution.
///
/// # Adequacy
/// - hypothesis: L3 — the fixtures accept a string made inside `map_err` before
///   a `?` in a loop and in the tail of a function that a loop calls, and
///   refuse one made inside `map_err` whose result is matched.
/// - witness: `tests::ui_cost_shape`
fn error_path<'tcx>(
    cx: &LateContext<'tcx>,
    closure: &Expr<'tcx>,
) -> Path
{
    let Node::Expr(call) = cx.tcx.parent_hir_node(closure.hir_id)
    else {
        return Path::Stays;
    };
    let ExprKind::MethodCall(..) = call.kind
    else {
        return Path::Stays;
    };
    if !cx
        .typeck_results()
        .type_dependent_def_id(call.hir_id)
        .is_some_and(|method| error_arm(cx.tcx, method) == ErrorArm::Builds)
    {
        return Path::Stays;
    }
    if let Node::Expr(branch) = cx.tcx.parent_hir_node(call.hir_id)
        && let Node::Expr(question) = cx.tcx.parent_hir_node(branch.hir_id)
        && matches!(
            question.kind,
            ExprKind::Match(_, _, MatchSource::TryDesugar(_))
        )
    {
        return Path::Leaves;
    }
    let mut child = call.hir_id;
    for (parent_id, node) in cx.tcx.hir_parent_iter(call.hir_id) {
        #[expect(
            clippy::wildcard_enum_match_arm,
            reason = "`Node` and `ExprKind` are rustc's, their variants moving with the pinned \
                      nightly; only a block's tail, a block, a `return` and the body's owner \
                      carry the value out"
        )]
        match node {
            Node::Block(block) if block.expr.is_some_and(|tail| tail.hir_id == child) => {},
            Node::Expr(parent) if matches!(parent.kind, ExprKind::Block(..)) => {},
            Node::Expr(parent) if matches!(parent.kind, ExprKind::Ret(_)) => return Path::Leaves,
            Node::Item(_) | Node::ImplItem(_) | Node::TraitItem(_) => return Path::Leaves,
            _ => return Path::Stays,
        }
        child = parent_id;
    }
    Path::Stays
}

/// Whether an iterated expression walks a number of elements fixed when the
/// program is built.
///
/// # Specification
/// - ensures: `Fixed` when `iterated`, or the base of the chain of iterator
///   adapters and `iter` calls it is built from, is an array, a reference to
///   one, or a range whose bounds are constants; `Open` otherwise.
/// - panics: none.
/// - executable: none — the predicate would repeat the walk down the receiver
///   chain the body makes.
///
/// # Adequacy
/// - hypothesis: L3 — the fixtures accept searches inside a `for` over an
///   array, a `for` over a range with literal bounds and an iterator chain
///   started from an array.
/// - witness: `tests::ui_cost_shape`
pub fn iteration_trip<'tcx>(
    cx: &LateContext<'tcx>,
    iterated: &Expr<'tcx>,
) -> Trip
{
    let mut current = iterated;
    loop {
        let held = cx.typeck_results().expr_ty(current).peel_refs();
        if held.is_array() {
            return Trip::Fixed;
        }
        if let Some(range) = higher::Range::hir(cx, current) {
            let constant = ConstEvalCtxt::new(cx);
            return match (range.start, range.end) {
                (Some(start), Some(end))
                    if constant.eval(start).is_some() && constant.eval(end).is_some() =>
                {
                    Trip::Fixed
                },
                _ => Trip::Open,
            };
        }
        #[expect(
            clippy::wildcard_enum_match_arm,
            reason = "`ExprKind` is rustc's, its variants moving with the pinned nightly; only an \
                      adapter or a borrow stands between a loop and the iterator it counts"
        )]
        match current.kind {
            ExprKind::MethodCall(_, receiver, ..)
                if matches!(iterator(cx.tcx, cx.typing_env(), held), Maybe::Present(())) =>
            {
                current = receiver;
            },
            ExprKind::AddrOf(_, _, inner) => current = inner,
            _ => return Trip::Open,
        }
    }
}

/// The local binding a place is rooted at.
///
/// # Specification
/// - ensures: follows fields, indexing, dereferences, borrows and argument-free
///   method calls that return a reference; `Present` with the local at the
///   root, `Absent(Constant)` for a constant or static item, and
///   `Absent(Temporary)` for any other root.
/// - panics: none.
///
/// # Adequacy
/// - hypothesis: L3 — the fixtures read receivers through a field of `self`,
///   through an accessor returning a slice, through a borrow, from a constant
///   and from a function's result.
/// - witness: `tests::ui_cost_shape`
#[spec(ensures: |output| !matches!(place.kind, ExprKind::Lit(_) | ExprKind::Call(..)) || matches!(output, Maybe::Absent(root_reading::Unrooted::Temporary)))]
pub fn place_root<'tcx>(
    cx: &LateContext<'tcx>,
    place: &'tcx Expr<'tcx>,
) -> Maybe<HirId, root_reading::Unrooted>
{
    let mut current = place;
    loop {
        #[expect(
            clippy::wildcard_enum_match_arm,
            reason = "`ExprKind` and `Res` are rustc's, their variants moving with the pinned \
                      nightly; only a projection, a borrow, a reference accessor or a path leads \
                      to a root"
        )]
        match current.kind {
            ExprKind::Field(base, _)
            | ExprKind::Index(base, ..)
            | ExprKind::Unary(UnOp::Deref, base)
            | ExprKind::AddrOf(_, _, base) => current = base,
            ExprKind::MethodCall(_, receiver, &[], _)
                if cx.typeck_results().expr_ty(current).is_ref() =>
            {
                current = receiver;
            },
            ExprKind::Path(ref path) => {
                return match cx.qpath_res(path, current.hir_id) {
                    Res::Local(local) => Maybe::Present(local),
                    Res::Def(DefKind::Const | DefKind::AssocConst | DefKind::Static { .. }, _) => {
                        Maybe::Absent(root_reading::Unrooted::Constant)
                    },
                    _ => Maybe::Absent(root_reading::Unrooted::Temporary),
                };
            },
            _ => return Maybe::Absent(root_reading::Unrooted::Temporary),
        }
    }
}

/// Whether a local binding is introduced inside a repetition.
///
/// # Specification
/// - ensures: `Inside` exactly when `scope` is an ancestor of the binding's
///   pattern, which holds for a closure's own parameters; `Outside` otherwise.
/// - panics: none.
///
/// # Adequacy
/// - hypothesis: L3 — the fixtures accept a search on a vector bound in the
///   loop body and on a closure parameter, and refuse one on a vector bound
///   before the loop.
/// - witness: `tests::ui_cost_shape`
#[spec(ensures: |output| (output == Binding::Inside) == cx.tcx.hir_parent_id_iter(local).any(|parent| parent == scope.hir_id))]
pub fn binding(
    cx: &LateContext<'_>,
    local: HirId,
    scope: &Expr<'_>,
) -> Binding
{
    if cx
        .tcx
        .hir_parent_id_iter(local)
        .any(|parent| parent == scope.hir_id)
    {
        Binding::Inside
    }
    else {
        Binding::Outside
    }
}

/// Whether a type, after references, has a length fixed by the type itself.
///
/// # Specification
/// - ensures: `Fixed` exactly when `held`, after references, is an array.
/// - panics: none.
///
/// # Adequacy
/// - hypothesis: L3 — the fixtures accept each lint's operation on an array
///   beside the refused vector form.
/// - witness: `tests::ui_cost_shape`
#[spec(ensures: |output| (output == Trip::Fixed) == held.peel_refs().is_array())]
pub fn length_trip(held: Ty<'_>) -> Trip
{
    if held.peel_refs().is_array() {
        Trip::Fixed
    }
    else {
        Trip::Open
    }
}

quenchant_shape::reason_enum! {
    /// A statement can be other than one of a block's statements.
    pub mod statement_reading {
        /// Why the expression has no statement position.
        #[derive(Clone, Copy, Debug, Eq, PartialEq)]
        pub enum NotAStatement {
            /// No block statement or block tail holds the expression.
            Unplaced,
        }
    }
}

/// A statement's place in its block.
#[derive(Clone, Copy, Debug)]
pub struct Placement<'tcx>
{
    /// The block that holds the statement.
    pub block: &'tcx Block<'tcx>,
    /// The statement's index; the block's tail expression is at
    /// `stmts.len()`.
    pub index: usize,
}

/// The block and statement index that hold an expression.
///
/// # Specification
/// - ensures: `Present` with the innermost block and the index of its
///   statement, or of its tail, that contains `hir_id`; `Absent` when none does
///   before an item.
/// - panics: none.
///
/// # Adequacy
/// - hypothesis: L3 — the fixtures reverse as a statement, inside an `if let`
///   statement and after a `let` of the suffix, and read a collection once
///   after its `let`.
/// - witness: `tests::ui_cost_shape`
#[spec(ensures: |output| match output {
    Maybe::Present(placement) => placement.index <= placement.block.stmts.len(),
    Maybe::Absent(_) => true,
})]
pub fn enclosing_statement<'tcx>(
    cx: &LateContext<'tcx>,
    hir_id: HirId,
) -> Maybe<Placement<'tcx>, statement_reading::NotAStatement>
{
    let mut child = hir_id;
    for (parent_id, node) in cx.tcx.hir_parent_iter(hir_id) {
        #[expect(
            clippy::wildcard_enum_match_arm,
            reason = "`Node` is rustc's, its variants moving with the pinned nightly; only a block \
                      places a statement, and only an item ends the search"
        )]
        match node {
            Node::Block(block) => {
                if let Some(index) = block
                    .stmts
                    .iter()
                    .position(|statement| statement.hir_id == child)
                {
                    return Maybe::Present(Placement { block, index });
                }
                if block.expr.is_some_and(|tail| tail.hir_id == child) {
                    return Maybe::Present(Placement {
                        block,
                        index: block.stmts.len(),
                    });
                }
            },
            Node::Item(_) | Node::ImplItem(_) | Node::TraitItem(_) => break,
            _ => {},
        }
        child = parent_id;
    }
    Maybe::Absent(statement_reading::NotAStatement::Unplaced)
}

quenchant_shape::reason_enum! {
    /// A value made in a repeated body can stay within the pass that made it.
    pub mod escape_reading {
        /// Why the value is not kept past its pass.
        #[derive(Clone, Copy, Debug, Eq, PartialEq)]
        pub enum Stays {
            /// The value, or the local bound to it, is only borrowed, mutated
            /// in place or explicitly dropped before the pass ends.
            Dropped,
        }
    }
}

/// A value's fate once a repeated body has made it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Escape
{
    /// The value is moved out of its place: pushed into an outer collection,
    /// returned, stored, handed on by value or captured by a moving closure.
    Escapes,
    /// The value is dropped at the end of the pass, its only uses borrows.
    Stays,
}

/// The moves and mutations a walk of a repeated body observes.
#[derive(Default)]
struct Moves
{
    /// The locals moved, each with the expression that moves it.
    locals: Vec<(HirId, HirId)>,
    /// The temporaries moved, by the expression that computes each.
    temporaries: HirIdSet,
    /// The locals borrowed mutably or assigned after their binding.
    mutated: HirIdSet,
}

impl Moves
{
    /// Record a mutation of the local a place is rooted in.
    ///
    /// # Specification
    /// - ensures: a place rooted in a local or a captured local records that
    ///   local in `mutated`; any other place records nothing.
    /// - panics: none.
    /// - executable: none — the record is the delegate's state.
    ///
    /// # Adequacy
    /// - hypothesis: L3 — the fixtures push into a fresh buffer and leave
    ///   another untouched.
    /// - witness: `tests::ui_cost_shape`
    fn record_mutation(
        &mut self,
        place_with_id: &PlaceWithHirId<'_>,
    )
    {
        match place_with_id.place.base {
            PlaceBase::Local(local) => {
                self.mutated.insert(local);
            },
            PlaceBase::Upvar(upvar) => {
                self.mutated.insert(upvar.var_path.hir_id);
            },
            PlaceBase::Rvalue | PlaceBase::StaticItem => {},
        }
    }
}

impl<'tcx> Delegate<'tcx> for Moves
{
    /// Record a move of a local or a temporary.
    ///
    /// # Specification
    /// - ensures: a moved local is recorded with `diag_expr_id`, and a moved
    ///   temporary by its own expression's id; a move out of a captured value
    ///   records the captured local.
    /// - panics: none.
    /// - executable: none — the record is the delegate's state.
    ///
    /// # Adequacy
    /// - hypothesis: L3 — the fixtures move a repeated body's value into an
    ///   outer vector, return it and capture it in a moving closure.
    /// - witness: `tests::ui_cost_shape`
    fn consume(
        &mut self,
        place_with_id: &PlaceWithHirId<'tcx>,
        diag_expr_id: HirId,
    )
    {
        match place_with_id.place.base {
            PlaceBase::Local(local) => self.locals.push((local, diag_expr_id)),
            PlaceBase::Upvar(upvar) => self.locals.push((upvar.var_path.hir_id, diag_expr_id)),
            PlaceBase::Rvalue => {
                self.temporaries.insert(place_with_id.hir_id);
            },
            PlaceBase::StaticItem => {},
        }
    }

    /// An ergonomic clone keeps the source in place.
    ///
    /// # Specification
    /// trivial.
    fn use_cloned(
        &mut self,
        _: &PlaceWithHirId<'tcx>,
        _: HirId,
    )
    {
    }

    /// A borrow keeps the value in place; a mutable one may change it.
    ///
    /// # Specification
    /// - ensures: a mutable or unique borrow records its place's local in
    ///   `mutated`; a shared borrow records nothing.
    /// - panics: none.
    /// - executable: none — the record is the delegate's state.
    ///
    /// # Adequacy
    /// - hypothesis: L3 — the fixtures push into a fresh buffer and only read
    ///   another.
    /// - witness: `tests::ui_cost_shape`
    fn borrow(
        &mut self,
        place_with_id: &PlaceWithHirId<'tcx>,
        _: HirId,
        bk: ty::BorrowKind,
    )
    {
        match bk {
            ty::BorrowKind::Mutable | ty::BorrowKind::UniqueImmutable => {
                self.record_mutation(place_with_id);
            },
            ty::BorrowKind::Immutable => {},
        }
    }

    /// An assignment changes the value in place.
    ///
    /// # Specification
    /// - ensures: the assigned place's local is recorded in `mutated`.
    /// - panics: none.
    /// - executable: none — the record is the delegate's state.
    ///
    /// # Adequacy
    /// - hypothesis: L3 — the fixtures push into a fresh buffer and leave
    ///   another untouched.
    /// - witness: `tests::ui_cost_shape`
    fn mutate(
        &mut self,
        assignee_place: &PlaceWithHirId<'tcx>,
        _: HirId,
    )
    {
        self.record_mutation(assignee_place);
    }

    /// A binding's initialization is neither a move nor a mutation.
    ///
    /// # Specification
    /// trivial.
    fn bind(
        &mut self,
        _: &PlaceWithHirId<'tcx>,
        _: HirId,
    )
    {
    }

    /// A fake read moves nothing.
    ///
    /// # Specification
    /// trivial.
    fn fake_read(
        &mut self,
        _: &PlaceWithHirId<'tcx>,
        _: FakeReadCause,
        _: HirId,
    )
    {
    }
}

/// Walk a repetition's body with [`Moves`].
///
/// # Specification
/// - ensures: the moves and mutations of the body of `scope`, the body of a
///   closure when `scope` is one and `scope` itself otherwise, with the body
///   that was walked.
/// - panics: none.
/// - executable: none — the outcome is the compiler's use walk.
///
/// # Adequacy
/// - hypothesis: L3 — the fixtures repeat bodies in loops and in per-element
///   closures.
/// - witness: `tests::ui_cost_shape`
fn walk_pass<'tcx>(
    cx: &LateContext<'tcx>,
    scope: &'tcx Expr<'tcx>,
) -> (Moves, &'tcx Expr<'tcx>)
{
    let walked = if let ExprKind::Closure(closure) = scope.kind {
        cx.tcx.hir_body(closure.body).value
    }
    else {
        scope
    };
    let mut moves = Moves::default();
    let Ok(()) =
        ExprUseVisitor::for_clippy(cx, walked.hir_id.owner.def_id, &mut moves).walk_expr(walked);
    (moves, walked)
}

/// The expression whose body a value's moves are read in: the innermost
/// closure between the value and its repetition, or the repetition itself.
///
/// # Specification
/// - requires: `scope` encloses `inner`.
/// - ensures: the first closure met walking up from `inner` before `scope`, or
///   `scope` when none is.
/// - panics: none.
/// - executable: none — the outcome is a walk up the HIR parents.
///
/// # Adequacy
/// - hypothesis: L3 — the fixtures move a value made inside a closure called
///   once within a loop.
/// - witness: `tests::ui_cost_shape`
fn pass_root<'tcx>(
    cx: &LateContext<'tcx>,
    inner: HirId,
    scope: &'tcx Expr<'tcx>,
) -> &'tcx Expr<'tcx>
{
    for (parent_id, node) in cx.tcx.hir_parent_iter(inner) {
        if parent_id == scope.hir_id {
            break;
        }
        if let Node::Expr(closure) = node
            && matches!(closure.kind, ExprKind::Closure(_))
        {
            return closure;
        }
    }
    scope
}

/// Whether a local bound inside a repetition is changed after its binding.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Mutation
{
    /// The pass borrows it mutably or assigns to it.
    Mutated,
    /// The pass only reads or moves it.
    Untouched,
}

/// Whether the pass of `scope` changes `local` after binding it.
///
/// # Specification
/// - ensures: `Mutated` exactly when the walk of `scope`'s body borrows `local`
///   mutably or assigns to it; its binding's initialization does not count.
/// - panics: none.
/// - executable: none — the outcome is the compiler's use walk, which a
///   predicate could only repeat.
///
/// # Adequacy
/// - hypothesis: L3 — the fixtures refuse an empty buffer pushed into and
///   accept one only read.
/// - witness: `tests::ui_cost_shape`
pub fn pass_mutation<'tcx>(
    cx: &LateContext<'tcx>,
    local: HirId,
    scope: &'tcx Expr<'tcx>,
) -> Mutation
{
    let (moves, _) = walk_pass(cx, pass_root(cx, local, scope));
    if moves.mutated.contains(&local) {
        Mutation::Mutated
    }
    else {
        Mutation::Untouched
    }
}

/// Whether a value made inside a repetition is moved out of the pass.
///
/// # Specification
/// - requires: `scope` is the loop or per-element closure that repeats `value`.
/// - ensures: when `value` initializes a plain `let` binding, `Escapes` exactly
///   when the walk of `scope`'s body moves that local other than into `drop`,
///   or swaps it out ([`swapped_out`]); when it initializes any other pattern,
///   `Escapes`. A value a closure returns ([`returned_by`]) escapes when that
///   closure is `scope`, is not an argument of a call, or is handed to a call
///   whose result is a reference; handed to any other call, the call's result
///   is judged in its place. Otherwise `Escapes` exactly when the walk moves
///   `value` itself.
/// - panics: none.
/// - executable: none — the outcome is the compiler's use walk, which a
///   predicate could only repeat.
///
/// # Adequacy
/// - hypothesis: L3 — the fixtures refuse a buffer only borrowed and mutated in
///   place, a temporary borrowed, and a value dropped by `drop`, and accept a
///   value pushed into an outer vector, returned from a per-element closure,
///   stored in a field, handed on by value and captured by a moving closure.
/// - witness: `tests::ui_cost_shape`
pub fn pass_escape<'tcx>(
    cx: &LateContext<'tcx>,
    value: &'tcx Expr<'tcx>,
    scope: &'tcx Expr<'tcx>,
) -> Escape
{
    let mut value = value;
    while let Maybe::Present(closure) = returned_by(cx, value) {
        if closure.hir_id == scope.hir_id {
            return Escape::Escapes;
        }
        let Node::Expr(call) = cx.tcx.parent_hir_node(closure.hir_id)
        else {
            return Escape::Escapes;
        };
        let handed = if let ExprKind::MethodCall(_, _, arguments, _)
        | ExprKind::Call(_, arguments) = call.kind
        {
            arguments
                .iter()
                .any(|argument| argument.hir_id == closure.hir_id)
        }
        else {
            false
        };
        if !handed || cx.typeck_results().expr_ty(call).is_ref() {
            return Escape::Escapes;
        }
        value = call;
    }
    let (moves, walked) = walk_pass(cx, pass_root(cx, value.hir_id, scope));
    #[expect(
        clippy::wildcard_enum_match_arm,
        reason = "`Node` is rustc's, its variants moving with the pinned nightly; only a `let` \
                  binds the value to a local"
    )]
    let bound = match cx.tcx.parent_hir_node(value.hir_id) {
        Node::LetStmt(binding) if binding.init.is_some_and(|init| init.hir_id == value.hir_id) => {
            match binding.pat.kind {
                PatKind::Binding(_, local, _, None) => Some(local),
                _ => return Escape::Escapes,
            }
        },
        _ => None,
    };
    let escapes = match bound {
        Some(local) => return moved_out(cx, &moves, walked, local),
        None => moves.temporaries.contains(&value.hir_id),
    };
    if escapes {
        Escape::Escapes
    }
    else {
        Escape::Stays
    }
}

/// Whether a local bound inside a repetition is moved out of its pass.
///
/// # Specification
/// - requires: `scope` is the loop or per-element closure whose pass binds
///   `local`.
/// - ensures: [`moved_out`] over the walk of the pass that binds `local`.
/// - panics: none.
/// - executable: none — the outcome is the compiler's use walk, which a
///   predicate could only repeat.
///
/// # Adequacy
/// - hypothesis: L3 — the fixtures refuse the item of a `for` loop that a local
///   iterator allocates and the pass only borrows, and accept one that the pass
///   pushes outward.
/// - witness: `tests::ui_cost_shape`
pub fn binding_escape<'tcx>(
    cx: &LateContext<'tcx>,
    local: HirId,
    scope: &'tcx Expr<'tcx>,
) -> Escape
{
    let (moves, walked) = walk_pass(cx, pass_root(cx, local, scope));
    moved_out(cx, &moves, walked, local)
}

/// Whether a walked pass moves a local out of it.
///
/// # Specification
/// - ensures: `Escapes` exactly when `moves` moves `local` other than into
///   `drop`, or the walk of `walked` swaps it out ([`swapped_out`]).
/// - panics: none.
/// - executable: none — the outcome is the compiler's use walk, which a
///   predicate could only repeat.
///
/// # Adequacy
/// - hypothesis: L3 — the fixtures refuse a value dropped by `drop` and accept
///   one pushed outward and one handed on by `mem::take`.
/// - witness: `tests::ui_cost_shape`
fn moved_out<'tcx>(
    cx: &LateContext<'tcx>,
    moves: &Moves,
    walked: &'tcx Expr<'tcx>,
    local: HirId,
) -> Escape
{
    let dropped = |mover: HirId| {
        let Node::Expr(call) = cx.tcx.parent_hir_node(mover)
        else {
            return false;
        };
        let ExprKind::Call(callee, &[_]) = call.kind
        else {
            return false;
        };
        let ExprKind::Path(ref path) = callee.kind
        else {
            return false;
        };
        cx.qpath_res(path, callee.hir_id)
            .opt_def_id()
            .is_some_and(|function| cx.tcx.is_diagnostic_item(sym::mem_drop, function))
    };
    let escapes = moves
        .locals
        .iter()
        .any(|&(moved, mover)| moved == local && !dropped(mover))
        || swapped_out(cx, walked, local) == Swap::Swapped;
    if escapes {
        Escape::Escapes
    }
    else {
        Escape::Stays
    }
}

/// Whether a pass hands a local's value on by swapping it out.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Swap
{
    /// `mem::take`, `mem::replace` or `mem::swap` borrows the local.
    Swapped,
    /// Nothing does.
    Kept,
}

/// Decide whether `walked` swaps the value of `local` out.
///
/// # Specification
/// - ensures: `Swapped` exactly when `walked`, closures aside, calls
///   `mem::take`, `mem::replace` or `mem::swap` with `&mut local` among its
///   arguments; `Kept` otherwise.
/// - panics: none.
/// - executable: none — the outcome is a walk of the body and the compiler's
///   name resolution.
///
/// # Adequacy
/// - hypothesis: L3 — the fixtures accept a word buffer whose contents
///   `mem::take` moves into an outer vector each pass.
/// - witness: `tests::ui_cost_shape`
fn swapped_out<'tcx>(
    cx: &LateContext<'tcx>,
    walked: &'tcx Expr<'tcx>,
    local: HirId,
) -> Swap
{
    let found = for_each_expr_without_closures(walked, |expr| {
        let ExprKind::Call(callee, arguments) = expr.kind
        else {
            return ControlFlow::Continue(());
        };
        let ExprKind::Path(ref path) = callee.kind
        else {
            return ControlFlow::Continue(());
        };
        let swapping = cx
            .qpath_res(path, callee.hir_id)
            .opt_def_id()
            .is_some_and(|function| {
                cx.tcx
                    .get_diagnostic_name(function)
                    .is_some_and(|name| matches!(name.as_str(), "mem_replace" | "mem_swap"))
                    || rustc_middle::ty::print::with_no_visible_paths!(
                        rustc_middle::ty::print::with_resolve_crate_name!(
                            cx.tcx.def_path_str(function)
                        )
                    ) == "core::mem::take"
            });
        let borrows_local = arguments.iter().any(|argument| {
            if let ExprKind::AddrOf(_, _, place) = argument.kind
                && let ExprKind::Path(ref place_path) = place.kind
            {
                cx.qpath_res(place_path, place.hir_id) == Res::Local(local)
            }
            else {
                false
            }
        });
        if swapping && borrows_local {
            ControlFlow::Break(())
        }
        else {
            ControlFlow::Continue(())
        }
    });
    if found.is_some() {
        Swap::Swapped
    }
    else {
        Swap::Kept
    }
}

quenchant_shape::reason_enum! {
    /// An expression can be something other than a closure's returned value.
    pub mod return_reading {
        /// Why the expression is not what a closure returns.
        #[derive(Clone, Copy, Debug, Eq, PartialEq)]
        pub enum Unreturned {
            /// Something other than block tails stands between it and a
            /// closure's body.
            Inner,
        }
    }
}

/// The closure whose returned value an expression is.
///
/// # Specification
/// - ensures: `Present(closure)` when `value` is the body of `closure`, or the
///   tail of a chain of blocks that is; `Absent` otherwise.
/// - panics: none.
/// - executable: none — the outcome is a walk up the HIR parents.
///
/// # Adequacy
/// - hypothesis: L3 — the fixtures return a copy from a per-element closure,
///   from a block-bodied one, and from a closure handed to `Option::map`.
/// - witness: `tests::ui_cost_shape`
pub fn returned_by<'tcx>(
    cx: &LateContext<'tcx>,
    value: &'tcx Expr<'tcx>,
) -> Maybe<&'tcx Expr<'tcx>, return_reading::Unreturned>
{
    let mut current = value.hir_id;
    loop {
        #[expect(
            clippy::wildcard_enum_match_arm,
            reason = "`Node` is rustc's, its variants moving with the pinned nightly; only a block \
                      tail or a closure body carries a returned value"
        )]
        match cx.tcx.parent_hir_node(current) {
            Node::Block(block) if block.expr.is_some_and(|tail| tail.hir_id == current) => {
                let Node::Expr(enclosing) = cx.tcx.parent_hir_node(block.hir_id)
                else {
                    return Maybe::Absent(return_reading::Unreturned::Inner);
                };
                if !matches!(enclosing.kind, ExprKind::Block(..)) {
                    return Maybe::Absent(return_reading::Unreturned::Inner);
                }
                current = enclosing.hir_id;
            },
            Node::Expr(closure) if matches!(closure.kind, ExprKind::Closure(_)) => {
                return Maybe::Present(closure);
            },
            _ => return Maybe::Absent(return_reading::Unreturned::Inner),
        }
    }
}

/// Whether an expression sits in code that diverges before its repetition
/// repeats.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Divergence
{
    /// An expression between it and the repetition never completes: a panic
    /// or another call returning `!`, or a block that ends in one.
    Diverges,
    /// Every enclosing expression up to the repetition can complete.
    Completes,
}

/// Decide whether `expr` is evaluated only on the way out of the program.
///
/// # Specification
/// - ensures: `Diverges` exactly when some expression enclosing `expr`,
///   strictly inside `scope`, has the never type; `Completes` otherwise.
/// - panics: none.
/// - executable: none — the outcome is a walk over the parents with their
///   types; a predicate could only repeat it.
///
/// # Adequacy
/// - hypothesis: L3 — the fixtures accept an allocation in a `panic!` message
///   and in an `assert!` message inside a loop.
/// - witness: `tests::ui_cost_shape`
pub fn divergence(
    cx: &LateContext<'_>,
    expr: &Expr<'_>,
    scope: &Expr<'_>,
) -> Divergence
{
    let typeck = cx.typeck_results();
    for (parent_id, node) in cx.tcx.hir_parent_iter(expr.hir_id) {
        if parent_id == scope.hir_id {
            break;
        }
        if let Node::Expr(parent) = node
            && typeck.expr_ty_opt(parent).is_some_and(Ty::is_never)
        {
            return Divergence::Diverges;
        }
        if let Node::Block(block) = node
            && block.expr.is_none()
            && block
                .stmts
                .last()
                .is_some_and(|statement| match statement.kind {
                    StmtKind::Semi(last) | StmtKind::Expr(last) => {
                        typeck.expr_ty_opt(last).is_some_and(Ty::is_never)
                    },
                    StmtKind::Let(_) | StmtKind::Item(_) => false,
                })
            && block
                .stmts
                .iter()
                .all(|statement| statement.hir_id != parent_id)
        {
            return Divergence::Diverges;
        }
    }
    Divergence::Completes
}

/// Whether a type owns a heap allocation, by its structure.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Ownership
{
    /// Some component is a `Box`, `Vec`, `VecDeque`, `String`, standard map,
    /// set, heap or list.
    Owning,
    /// Some component's ownership cannot be read: a type parameter, an
    /// opaque or unnormalized type, a trait object, or a foreign type with a
    /// destructor whose fields show no owning component.
    Unknown,
    /// No component owns, and some is an `Rc`, an `Arc` or a weak reference
    /// to one: a copy bumps a count.
    Refcounted,
    /// No component owns or counts: a copy is a copy of the value's bytes.
    Plain,
}

/// Classify a type by the heap allocations its value owns.
///
/// # Specification
/// - ensures: walks `held` through ADT fields instantiated with their
///   arguments, every variant included, tuple and array elements and closure
///   captures, stopping at references, raw and function pointers and
///   `PhantomData`; answers `Owning` when a component is a `Box` or a standard
///   owning collection, else `Unknown` when one is unreadable or a foreign type
///   with a destructor was walked, else `Refcounted` when one is an `Rc`, `Arc`
///   or weak reference, else `Plain`.
/// - panics: none.
///
/// # Termination
/// - reason: no recursion; the walk is a worklist over component types.
/// - measure: the number of distinct component types not yet visited.
/// - boundedness: a type's components are finitely many distinct types, and
///   each is visited once.
/// - input recursion: none.
///
/// # Adequacy
/// - hypothesis: L3 — the fixtures refuse a copied `String`, a struct holding a
///   vector and an enum with a boxed variant, and accept a `Copy` struct, a
///   struct of plain fields, an `Rc` and a type parameter.
/// - witness: `tests::ui_cost_shape`
#[spec(ensures: |output| !held.is_ref() || output == Ownership::Plain)]
pub fn heap_ownership<'tcx>(
    tcx: TyCtxt<'tcx>,
    typing_env: TypingEnv<'tcx>,
    held: Ty<'tcx>,
) -> Ownership
{
    let mut pending = vec![held];
    let mut seen = HashSet::new();
    let mut unknown = false;
    let mut counted = false;
    while let Some(next) = pending.pop() {
        let next = tcx
            .try_normalize_erasing_regions(typing_env, Unnormalized::new_wip(next))
            .unwrap_or(next);
        if !seen.insert(next) {
            continue;
        }
        #[expect(
            clippy::wildcard_enum_match_arm,
            reason = "`TyKind` is rustc's type kind, whose variants move with the pinned nightly; \
                      only ADTs, tuples, arrays, slices and closures hold components, and only \
                      parameters and opaque types hide them"
        )]
        match *next.kind() {
            ty::Adt(definition, args) => {
                if definition.is_box() {
                    return Ownership::Owning;
                }
                if let Maybe::Present(name) = standard_name(tcx, definition.did()) {
                    match name.as_str() {
                        "Vec" | "VecDeque" | "String" | "HashMap" | "HashSet" | "BTreeMap"
                        | "BTreeSet" | "BinaryHeap" | "LinkedList" => return Ownership::Owning,
                        "Rc" | "Arc" | "RcWeak" | "ArcWeak" => {
                            counted = true;
                            continue;
                        },
                        _ => {},
                    }
                }
                if definition.is_phantom_data() {
                    continue;
                }
                if !definition.did().is_local() && definition.has_dtor(tcx) {
                    unknown = true;
                }
                pending.extend(
                    definition
                        .all_fields()
                        .map(|field| field.ty(tcx, args).skip_norm_wip()),
                );
            },
            ty::Tuple(elements) => pending.extend(elements.iter()),
            ty::Array(element, _) | ty::Slice(element) | ty::Pat(element, _) => {
                pending.push(element);
            },
            ty::Closure(_, args) => pending.extend(args.as_closure().upvar_tys()),
            ty::Bool
            | ty::Char
            | ty::Int(_)
            | ty::Uint(_)
            | ty::Float(_)
            | ty::Str
            | ty::Ref(..)
            | ty::RawPtr(..)
            | ty::FnPtr(..)
            | ty::FnDef(..)
            | ty::Never
            | ty::Foreign(_) => {},
            _ => unknown = true,
        }
    }
    if unknown {
        Ownership::Unknown
    }
    else if counted {
        Ownership::Refcounted
    }
    else {
        Ownership::Plain
    }
}
