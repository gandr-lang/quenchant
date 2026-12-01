//! A collection cloned whole into a binding whose first use is `retain`.
//!
//! `let mut kept = source.clone(); kept.retain(keep);` copies every element of
//! `source` and then drops each one that `keep` refuses: it allocates for the
//! whole collection and pays a copy and a drop for each element it does not
//! keep. A filter over the source, collected, allocates and copies only what
//! is kept: `source.iter().filter(keep).cloned().collect()`.
//!
//! Clippy's `manual_retain` refuses the other direction, a collection filtered
//! into itself by a collect, and suggests `retain`. That rewrite has no clone,
//! so the two lints do not refuse one site. No Clippy lint refuses a whole
//! collection cloned and then retained.
//!
//! # Boundaries
//!
//! The shape is read from the statements of one block: a `let` whose
//! initializer is `clone()`, `to_vec()` or `to_owned()` of a whole collection,
//! and a statement that is the binding's `retain(…)` or `retain_mut(…)` call,
//! with no use of the binding between the two. The initializer's type decides
//! what a collection is: a `Vec`, a `VecDeque`, a `BinaryHeap`, a `String`, a
//! `BTreeSet`, a `BTreeMap`, a `HashSet` or a `HashMap`, each of which has
//! `retain`.
//!
//! A `retain` after another use of the binding is accepted, because that use
//! can need the whole collection. A binding that a value moves into is
//! accepted, because no element is copied. A `retain` nested in a branch or a
//! closure is accepted, because it runs on only some paths.

use anodized::spec;
use clippy_utils::diagnostics::span_lint_and_help;
use clippy_utils::visitors::is_local_used;
use quenchant_shape::shape::Maybe;
use rustc_hir::Expr;
use rustc_hir::ExprKind;
use rustc_hir::Node;
use rustc_hir::QPath;
use rustc_hir::StmtKind;
use rustc_hir::def::Res;
use rustc_lint::LateContext;
use rustc_lint::LateLintPass;
use rustc_lint::declare_lint;
use rustc_lint::impl_lint_pass;
use rustc_middle::ty;
use rustc_middle::ty::Ty;

use crate::cost_shape::Inspection;
use crate::cost_shape::Machinery;
use crate::cost_shape::enclosing_statement;
use crate::cost_shape::inspection;
use crate::walk_summary::standard_name;

declare_lint! {
    /// ### What it does
    ///
    /// Refuses `retain(…)` or `retain_mut(…)` on a local binding whose `let` initializer is `clone()`, `to_vec()` or `to_owned()` of a whole `Vec`, slice, `VecDeque`, `BinaryHeap`, `String`, `str`, `BTreeSet`, `BTreeMap`, `HashSet` or `HashMap`, when the call is the next use of the binding and a statement of the block that holds the `let`.
    ///
    /// ### Why is this bad?
    ///
    /// The clone allocates for the whole collection and copies each element; the `retain` then drops each element that it refuses. A filter over the source, collected, allocates and copies only the elements that it keeps.
    ///
    /// ### Accepted forms
    ///
    /// A `retain` after another use of the binding, which can need the whole collection. A binding that a value moves into, which copies nothing. A `retain` in a branch or a closure, which runs on only some paths.
    ///
    /// ### Clippy
    ///
    /// `manual_retain` suggests `retain` for a collection filtered into itself; that site has no clone. No Clippy lint refuses a clone before a `retain`.
    ///
    /// ### Example
    ///
    /// ```rust,ignore
    /// let mut shadowed = module.recognition().shadowed().to_vec();
    /// shadowed.retain(|shadow| own(shadow.span));
    /// ```
    ///
    /// Use instead:
    ///
    /// ```rust,ignore
    /// let shadowed: Vec<_> = module
    ///     .recognition()
    ///     .shadowed()
    ///     .iter()
    ///     .filter(|shadow| own(shadow.span))
    ///     .copied()
    ///     .collect();
    /// ```
    pub RETAIN_AFTER_CLONE,
    Deny,
    "a collection is cloned whole and then retained, in place of a filtered collect"
}

quenchant_shape::reason_enum! {
    /// A `retain` can need the collection that its binding holds.
    pub mod retention_reading {
        /// Why the `retain` is not refused.
        #[derive(Clone, Copy, Debug, Eq, PartialEq)]
        pub enum Kept {
            /// The call is not `retain` or `retain_mut` of a standard
            /// collection.
            OtherMethod,
            /// The receiver is not a local binding.
            OtherReceiver,
            /// The call is not a statement of the block that holds the
            /// binding's `let`, or a statement between the two uses the
            /// binding.
            LaterUse,
            /// The binding's initializer is not a clone of a whole collection.
            NoCopy,
        }
    }
}

/// The kind of collection a refused clone copies, which names its filtered
/// collect.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Collection
{
    /// A collection of elements: collect `iter().filter(…).cloned()`.
    Elements,
    /// A map: collect `iter().filter(…)` with each kept pair cloned.
    Pairs,
    /// A string: collect `chars().filter(…)`.
    Characters,
}

/// Retain-after-clone policy; specification clauses are left to
/// `spec_clause_traversal`.
#[repr(transparent)]
pub struct RetainAfterClone
{
    /// The machinery every cost-shape pass takes.
    machinery: Machinery,
}

impl RetainAfterClone
{
    /// The pass over the shared machinery.
    ///
    /// # Specification
    /// trivial.
    #[must_use]
    pub const fn new(machinery: Machinery) -> Self
    {
        Self { machinery }
    }
}

impl_lint_pass!(RetainAfterClone => [RETAIN_AFTER_CLONE]);

impl<'tcx> LateLintPass<'tcx> for RetainAfterClone
{
    /// Report each `retain` of a binding that a whole collection was cloned
    /// into.
    ///
    /// # Specification
    /// - ensures: reports every expression [`retention`] answers `Present` for,
    ///   with the filtered collect of its collection as help.
    /// - ensures: expressions from macro expansions and inside `spec`
    ///   attributes are not inspected ([`inspection`]).
    /// - panics: none.
    /// - executable: none — rustc emits diagnostics without a queryable
    ///   per-call diagnostic result.
    ///
    /// # Adequacy
    /// - hypothesis: L3 — the fixtures refuse each collection cloned and then
    ///   retained, and accept each exception beside them.
    /// - witness: `tests::ui_cost_shape`
    fn check_expr(
        &mut self,
        cx: &LateContext<'tcx>,
        expr: &'tcx Expr<'tcx>,
    )
    {
        if inspection(&self.machinery.regions, expr) == Inspection::Skipped {
            return;
        }
        let Maybe::Present(collection) = retention(cx, expr)
        else {
            return;
        };
        let help = match collection {
            Collection::Elements => "collect `iter().filter(…).cloned()` from the source instead",
            Collection::Pairs => {
                "collect `iter().filter(…)` from the source, with each kept key and value cloned, \
                 instead"
            },
            Collection::Characters => "collect `chars().filter(…)` from the source instead",
        };
        span_lint_and_help(
            cx,
            RETAIN_AFTER_CLONE,
            expr.span,
            "this retains part of a collection that the binding's `let` cloned whole",
            None,
            help,
        );
    }
}

/// Decide whether an expression retains part of a collection that its
/// binding's `let` cloned whole.
///
/// # Specification
/// - ensures: `Present` with the collection's kind when `expr` is `retain(…)`
///   or `retain_mut(…)` of a standard collection ([`retaining`]) on a path to a
///   local, `expr` is a whole statement of the block that holds the local's
///   `let`, no statement between the two uses the local, and the `let`
///   initializer is a clone of a whole collection ([`copied_whole`]).
/// - ensures: `Absent(OtherMethod)` for every other call;
///   `Absent(OtherReceiver)` when the receiver is not a local;
///   `Absent(LaterUse)` when the call is not such a statement or a statement
///   between uses the local; `Absent(NoCopy)` when the initializer is not such
///   a clone.
/// - panics: none.
/// - executable: none — the predicate would repeat the block walk the body
///   makes.
///
/// # Adequacy
/// - hypothesis: L3 — the fixtures refuse a copied slice, a cloned vector with
///   `retain` and with `retain_mut`, a cloned string, each standard set and
///   map, a deque and a heap, and accept a filtered collect, a use between the
///   clone and the `retain`, a moved value, a `retain` in a branch, a parameter
///   and a local type's `retain`.
/// - witness: `tests::ui_cost_shape`
pub fn retention<'tcx>(
    cx: &LateContext<'tcx>,
    expr: &'tcx Expr<'tcx>,
) -> Maybe<Collection, retention_reading::Kept>
{
    let ExprKind::MethodCall(_, receiver, &[_], _) = expr.kind
    else {
        return Maybe::Absent(retention_reading::Kept::OtherMethod);
    };
    if let Maybe::Absent(reason) = retaining(cx, expr) {
        return Maybe::Absent(reason);
    }
    let ExprKind::Path(QPath::Resolved(None, path)) = receiver.kind
    else {
        return Maybe::Absent(retention_reading::Kept::OtherReceiver);
    };
    let Res::Local(local) = path.res
    else {
        return Maybe::Absent(retention_reading::Kept::OtherReceiver);
    };
    let not_next = Maybe::Absent(retention_reading::Kept::LaterUse);
    let Maybe::Present(retain_at) = enclosing_statement(cx, expr.hir_id)
    else {
        return not_next;
    };
    let whole_statement = retain_at
        .block
        .stmts
        .get(retain_at.index)
        .is_some_and(|statement| match statement.kind {
            StmtKind::Semi(call) | StmtKind::Expr(call) => call.hir_id == expr.hir_id,
            StmtKind::Let(_) | StmtKind::Item(_) => false,
        });
    if !whole_statement {
        return not_next;
    }
    let Node::LetStmt(binding) = cx.tcx.parent_hir_node(local)
    else {
        return not_next;
    };
    let Some(initializer) = binding.init
    else {
        return not_next;
    };
    let Maybe::Present(binding_at) = enclosing_statement(cx, binding.hir_id)
    else {
        return not_next;
    };
    if binding_at.block.hir_id != retain_at.block.hir_id || binding_at.index >= retain_at.index {
        return not_next;
    }
    let between = retain_at
        .block
        .stmts
        .get(binding_at.index.saturating_add(1) .. retain_at.index)
        .unwrap_or_default();
    if between
        .iter()
        .any(|statement| is_local_used(cx, statement, local))
    {
        return not_next;
    }
    copied_whole(cx, initializer)
}

/// Whether a call is `retain` or `retain_mut` of a standard collection.
///
/// # Specification
/// - ensures: `Present` exactly when the call resolves to an inherent method
///   named `retain` or `retain_mut` of a type that [`collection`] reads as a
///   collection; `Absent(OtherMethod)` otherwise, a local type's method of the
///   same name included.
/// - panics: none.
///
/// # Adequacy
/// - hypothesis: L3 — the fixtures refuse `retain` of each standard collection
///   and `retain_mut` of a vector, and accept a local type's `retain`.
/// - witness: `tests::ui_cost_shape`
#[spec(ensures: |output| match output {
    Maybe::Present(()) => cx.typeck_results().type_dependent_def_id(call.hir_id).is_some(),
    Maybe::Absent(_) => true,
})]
fn retaining(
    cx: &LateContext<'_>,
    call: &Expr<'_>,
) -> Maybe<(), retention_reading::Kept>
{
    let not_a_retain = Maybe::Absent(retention_reading::Kept::OtherMethod);
    let Some(def_id) = cx.typeck_results().type_dependent_def_id(call.hir_id)
    else {
        return not_a_retain;
    };
    if !matches!(cx.tcx.item_name(def_id).as_str(), "retain" | "retain_mut") {
        return not_a_retain;
    }
    let Some(implementation) = cx.tcx.inherent_impl_of_assoc(def_id)
    else {
        return not_a_retain;
    };
    let owner = cx
        .tcx
        .type_of(implementation)
        .instantiate_identity()
        .skip_norm_wip();
    match collection(cx, owner) {
        Maybe::Present(_) => Maybe::Present(()),
        Maybe::Absent(_) => not_a_retain,
    }
}

/// Classify a binding's initializer as a clone of a whole collection.
///
/// # Specification
/// - ensures: `Present` with the collection's kind when `initializer` is a call
///   of `clone`, `to_vec` or `to_owned` with no argument whose type
///   [`collection`] reads as a collection; `Absent(NoCopy)` otherwise.
/// - panics: none.
///
/// # Adequacy
/// - hypothesis: L3 — the fixtures refuse `to_vec()` of a slice, `to_owned()`
///   of a `str` and `clone()` of each collection, and accept a value moved out
///   of a function call.
/// - witness: `tests::ui_cost_shape`
#[spec(ensures: |output| match output {
    Maybe::Present(_) => matches!(initializer.kind, ExprKind::MethodCall(_, _, &[], _)),
    Maybe::Absent(_) => true,
})]
fn copied_whole(
    cx: &LateContext<'_>,
    initializer: &Expr<'_>,
) -> Maybe<Collection, retention_reading::Kept>
{
    let not_a_copy = Maybe::Absent(retention_reading::Kept::NoCopy);
    let ExprKind::MethodCall(segment, _, &[], _) = initializer.kind
    else {
        return not_a_copy;
    };
    if !matches!(segment.ident.name.as_str(), "clone" | "to_vec" | "to_owned") {
        return not_a_copy;
    }
    match collection(cx, cx.typeck_results().expr_ty(initializer)) {
        Maybe::Present(kind) => Maybe::Present(kind),
        Maybe::Absent(_) => not_a_copy,
    }
}

quenchant_shape::reason_enum! {
    /// A type can be something other than a standard collection with
    /// `retain`.
    mod collection_reading {
        /// Why the type is not such a collection.
        #[derive(Clone, Copy, Debug, Eq, PartialEq)]
        pub enum NotACollection {
            /// The type is not a standard `Vec`, `VecDeque`, `BinaryHeap`,
            /// `String`, `BTreeSet`, `BTreeMap`, `HashSet` or `HashMap`.
            OtherType,
        }
    }
}

/// The kind of standard collection with `retain` that a type is.
///
/// # Specification
/// - ensures: `Present(Elements)` for a `Vec`, a `VecDeque`, a `BinaryHeap`, a
///   `BTreeSet` or a `HashSet`; `Present(Pairs)` for a `BTreeMap` or a
///   `HashMap`; `Present(Characters)` for a `String`; `Absent(OtherType)` for
///   every other type, a reference to a collection included.
/// - panics: none.
///
/// # Adequacy
/// - hypothesis: L3 — the fixtures clone each of the eight collections, and
///   accept a local type with a `retain` method.
/// - witness: `tests::ui_cost_shape`
#[spec(ensures: |output| match output {
    Maybe::Present(_) => matches!(held.kind(), ty::Adt(..)),
    Maybe::Absent(_) => true,
})]
fn collection(
    cx: &LateContext<'_>,
    held: Ty<'_>,
) -> Maybe<Collection, collection_reading::NotACollection>
{
    let other = Maybe::Absent(collection_reading::NotACollection::OtherType);
    let ty::Adt(definition, _) = *held.kind()
    else {
        return other;
    };
    let Maybe::Present(name) = standard_name(cx.tcx, definition.did())
    else {
        return other;
    };
    match name.as_str() {
        "Vec" | "VecDeque" | "BinaryHeap" | "BTreeSet" | "HashSet" => {
            Maybe::Present(Collection::Elements)
        },
        "BTreeMap" | "HashMap" => Maybe::Present(Collection::Pairs),
        "String" => Maybe::Present(Collection::Characters),
        _ => other,
    }
}
