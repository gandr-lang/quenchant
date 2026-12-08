//! Compiler-visible policy boundaries, kept separate from verification
//! evidence.
//!
//! Layout and signature rules constrain the type-level approximation. Call and
//! ownership graphs expose different routes to recursion. Their findings are
//! useful refutations within those analyses, not general termination proofs.
//!
//! The remaining rules read authored rustdoc: specification presence, adequacy
//! grammar, and declared judgment scrutinees; and, opted into per crate, the
//! executable predicate and adequacy section a clause-bearing specification
//! owes. A correctly shaped statement has not thereby been satisfied. Runnable
//! witness resolution belongs to `quenchant-gates`, which can inspect the
//! workspace inventory that a lint pass cannot see.
//!
//! # Items
//!
//! The `answer_totality` group reads tables the consumer writes in its Dylint
//! configuration: `dishonest_constructors` and `dishonest_spellings` name the
//! placeholder answers a presenter may build only under an `expect` with its
//! reason (`dishonest_answer`); `presenters` names an enum and the functions
//! whose arms must name each of its variants (`presenter_coverage`); the
//! `productions` table names a marker, the grammar's rule constructor and its
//! builder sources, whose two rule sets must be equal up to a justified
//! `unproduced` list (`mold_coverage`). The group is the static half of a
//! presenter's answer guarantee; the runtime sweep over a corpus stays the
//! other half.
//!
//! The `rustdoc_shape` group holds module documentation to a shape
//! ([`doc_shape`]). Nine `deny` lints refuse a standard-library operation
//! whose cost is wrong for its receiver's type ([`cost_shape`]), and
//! `allocation_free_region` refuses an allocation reachable from a function
//! whose `# Cost` section marks it allocation-free in steady state. In a
//! crate the consumer names, it also refuses an allocation that its function
//! does not declare ([`allocation_free_region`]). `pool_only_threads`, opted
//! into per consumer, refuses a thread or a pool started outside the
//! consumer's work pool, unless the site states why it owns its thread
//! ([`pool_only_threads`]). `result_static_needs_a_home`, opted into per
//! consumer, refuses a `static` that holds computed results, unless it names
//! the store it fronts ([`result_static`]).
//! `trait_object`, configured by the consumer class by class, refuses a trait
//! object of a configured class, unless the site states why it keeps it
//! ([`trait_object`]).
//! `std_container`, configured by the consumer crate by crate, refuses a `Vec`,
//! a `String` or an `Arc` of `alloc` in a listed crate, unless the site states
//! why it keeps it ([`std_container`]).
//! `embedded_source`, configured by the consumer, refuses a multi-line literal
//! that reaches the type a parser reads, so the source lives in a file
//! ([`embedded_source`]).
//!
//! # Boundaries
//!
//! Authorship is determined from both the declaration and its name. A foreign
//! macro can manufacture a method while reusing an author's identifier; that
//! generated sibling must not acquire the author's documentation obligation by
//! token coincidence. This distinction never makes a generated assertion
//! failure safe to ignore.
//!
//! Specification fixtures use the public facade and its pinned backend. The
//! `cdylib` itself links compiler internals, so its compiler, Clippy source,
//! and Dylint driver are one compatibility boundary.

#![feature(rustc_private)]
#![expect(
    unstable_features,
    reason = "rustc_private is the lint driver's substrate"
)]

extern crate alloc;
extern crate rustc_ast;
extern crate rustc_attr_ir;
extern crate rustc_data_structures;

extern crate rustc_errors;
extern crate rustc_hir;
extern crate rustc_hir_typeck;
extern crate rustc_interface;
extern crate rustc_lexer;
extern crate rustc_lint;
extern crate rustc_middle;
extern crate rustc_session;
extern crate rustc_span;
extern crate rustc_structures;

mod adequacy;
mod allocation_free_region;
mod allocation_in_repeated_body;
mod answer_totality;
mod arithmetic;
mod bucket_per_key;
mod callgraph;
mod clause_cost;
mod clone_in_loop;
mod collect_read_once;
mod cost_shape;
mod count_comparison;
mod crate_list;
mod dishonest_answer;
mod doc_shape;
mod embedded_source;
mod erased_error;
mod evidence;
mod executable;
mod front_shift;
mod graph;
mod judgement;
mod linear_search;
mod maybe_shape;
mod mold_coverage;
mod option_field;
mod option_signature;
mod ownership;
mod pool_only_threads;
mod presenter_coverage;
mod raw_pointer;
mod repetition;
mod result_static;
mod retain_after_clone;
mod reverse_after_build;
mod rustdoc;
mod safety;
mod semantic;
mod signature;
mod specification;
#[cfg(test)]
mod specification_tests;
mod std_container;
mod termination;
mod trait_object;
mod walk_summary;

use alloc::sync::Arc;
use std::collections::HashMap;

use anodized::spec;
use clippy_utils::diagnostics::span_lint;
use clippy_utils::diagnostics::span_lint_hir;
use clippy_utils::diagnostics::span_lint_hir_and_then;
use clippy_utils::trait_ref_of_method;
use quenchant_shape::shape::Maybe;
use rustc_attr_ir::ReprAttr;
use rustc_attr_ir::find_attr;
use rustc_hir::Body;
use rustc_hir::CRATE_HIR_ID;
use rustc_hir::FnDecl;
use rustc_hir::ForeignItem;
use rustc_hir::ForeignItemKind;
use rustc_hir::HirId;
use rustc_hir::Item;
use rustc_hir::ItemKind;
use rustc_hir::OwnerId;
use rustc_hir::TraitFn;
use rustc_hir::TraitItem;
use rustc_hir::TraitItemKind;
use rustc_hir::def_id::LocalDefId;
use rustc_hir::intravisit::FnKind;
use rustc_lint::LateContext;
use rustc_lint::LateLintPass;
use rustc_lint::Level;
use rustc_lint::LintId;
use rustc_lint::LintStore;
use rustc_lint::declare_lint;
use rustc_lint::impl_lint_pass;
use rustc_middle::lint::LintLevelSource;
use rustc_session::Session;
use rustc_span::Span;
use rustc_span::hygiene::ExpnKind;
use rustc_span::hygiene::MacroKind;
use rustc_span::sym;

use crate::adequacy::ADEQUACY_BLOCK_GRAMMAR;
use crate::adequacy::ADEQUACY_PRESENT;
use crate::adequacy::WorkflowAdequacy;
use crate::callgraph::CallEdge;
use crate::callgraph::FunctionNode;
use crate::callgraph::local_call_edges;
use crate::callgraph::parameter_binding_ids;
use crate::callgraph::recursive_sccs;
use crate::executable::AttributeCollector;
use crate::executable::AttributeIndex;
use crate::executable::SPEC_ATTRIBUTE_PRESENT;
use crate::executable::SPEC_ATTRIBUTE_UNQUALIFIED;
use crate::executable::SpecificationSpelling;
use crate::judgement::MODE_DISPATCH_WILDCARD;
use crate::judgement::WorkflowJudgement;
use crate::ownership::AdtNode;
use crate::ownership::NonOwningAllowList;
use crate::ownership::non_owning_allow_list;
use crate::ownership::owning_cycles;
use crate::semantic::DiagnosticText;
use crate::semantic::ExpectationOnItem;
use crate::semantic::NonLocalTraitImpl;
use crate::semantic::TransparentReprDeclared;
use crate::signature::check_fn_decl;
use crate::specification::SPECIFICATION_PRESENT;
use crate::specification::WorkflowSpecification;
use crate::specification::name_authored;
use crate::termination::termination_defect;

dylint_linting::dylint_library!();

declare_lint! {
    /// ### What it does
    ///
    /// A one-field named or tuple struct must make its transparent layout explicit.
    ///
    /// ### Why is this bad?
    ///
    /// The policy uses single-field structs as semantic domain wrappers. Making
    /// their transparent representation explicit preserves the intended
    /// ABI/layout specification while the wrapper stays nominal at the type
    /// boundary.
    ///
    /// ### Example
    ///
    /// ```rust
    /// struct UserId(u64);
    /// ```
    ///
    /// Explicit layout:
    ///
    /// ```rust
    /// #[repr(transparent)]
    /// struct UserId(u64);
    /// ```
    pub SINGLE_FIELD_STRUCT_NEEDS_TRANSPARENT_REPR,
    Deny,
    "single-field structs must declare #[repr(transparent)]"
}

declare_lint! {
    /// ### What it does
    ///
    /// Workspace-authored signatures must reach a nominal boundary before exposing primitives, including beneath structural layers, inspected containers, and aliases.
    ///
    /// ### Why is this bad?
    ///
    /// Nominal domain types distinguish meanings that share a primitive representation. This check recognizes local transparent boundaries; field privacy, conversion discipline, and the adequacy of the domain meaning remain separate Clippy and review obligations.
    ///
    /// ### Example
    ///
    /// ```rust
    /// fn parse(offset: usize) -> Option<bool> { Some(true) }
    /// ```
    ///
    /// An interface retaining domain roles and absence evidence:
    ///
    /// ```rust
    /// #[repr(transparent)]
    /// struct ByteOffset(usize);
    ///
    /// #[repr(transparent)]
    /// struct ParseSucceeded(bool);
    ///
    /// quenchant_shape::reason_enum! {
    ///     mod parse_attempt {
    ///         pub enum Pending { MoreInputRequired }
    ///     }
    /// }
    ///
    /// trait Parser {
    ///     fn parse(&self, offset: ByteOffset)
    ///         -> quenchant_shape::shape::Maybe<ParseSucceeded, parse_attempt::Pending>;
    /// }
    /// ```
    pub PRIMITIVE_SIGNATURE,
    Deny,
    "function signatures must use semantic wrappers instead of Rust primitives"
}

declare_lint! {
    /// ### What it does
    ///
    /// Every local function in a recursive call component receives a denial.
    ///
    /// ### Why is this bad?
    ///
    /// Input-dependent call depth can exhaust the stack because Rust supplies no tail-call elimination guarantee. An explicit worklist, heap continuation stack, or loop makes that control state bounded independently of the host call stack.
    ///
    /// ### The exception
    ///
    /// An approved exception is item-local `#[expect(recursion_forbidden, reason = "...")]` plus a complete `# Termination` section containing ordered `reason`, `measure`, `boundedness`, and `input recursion` bullets. Enclosing lint levels do not confer approval. A no-input-recursion claim is refuted by a cycle edge carrying parameter-derived data, including when explanatory prose follows the claim.
    ///
    /// ### Blind spots
    ///
    /// Only recovered local HIR edges participate. Derived-trait calls through external generics, compiler-generated drop glue, and definition-erasing function-pointer coercions can hide cycles. A bound function item retains `FnDef` identity and remains resolvable. Calls inside closures count conservatively against the function constructing the closure.
    ///
    /// ### Example
    ///
    /// ```rust
    /// fn depth(node: Node) -> Depth { depth(node.child()) }
    /// ```
    ///
    /// Explicit iteration:
    ///
    /// ```rust
    /// fn depth(node: Node) -> Depth {
    ///     let mut pending = vec![node];
    ///     let mut depth = Depth::ZERO;
    ///     while let Some(node) = pending.pop() {
    ///         depth = depth.next();
    ///         pending.extend(node.children());
    ///     }
    ///     depth
    /// }
    /// ```
    pub RECURSION_FORBIDDEN,
    Deny,
    "recursive call cycles are forbidden; write the iterative form"
}

declare_lint! {
    /// ### What it does
    ///
    /// Local ADTs are denied when owned fields can lead back to the same type.
    ///
    /// ### Why is this bad?
    ///
    /// Ownership-linked recursion can make destruction and derived cloning recurse with data depth even when no authored function does. Their generated behavior is outside the call graph. Flat arenas and interning tables make children identities rather than recursively owned nodes.
    ///
    /// ### What forms an edge
    ///
    /// Ownership follows instantiated field types. `Vec<Self>` can close a cycle; a box containing only an arena index does not. Arrays, slices, and tuples own their components. Local generic positions use inferred field ownership, while external positions are conservatively owning. References, raw pointers, function pointers, closures, trait objects, `PhantomData`, and `Weak` contribute no edge in this analysis.
    ///
    /// ### The allow-list
    ///
    /// External generics can be declared non-owning in workspace `dylint.toml` only with a justification:
    ///
    /// ```toml
    /// [quenchant-dylints]
    /// non_owning_generics = [
    ///   { path = "std::ptr::NonNull", justification = "holds a raw pointer; its drop never touches the pointee" },
    /// ]
    /// ```
    ///
    /// A missing justification leaves the external type conservatively owning and produces a configuration diagnostic.
    ///
    /// ### Blind spots
    ///
    /// Trait objects, closure captures, and raw pointers can hide a concrete return path and therefore escape this type-identity analysis.
    ///
    /// ### Example
    ///
    /// ```rust
    /// enum Expr {
    ///     Lit(Literal),
    ///     Add(Box<Expr>, Box<Expr>),
    /// }
    /// ```
    ///
    /// Flat identity-addressed storage:
    ///
    /// ```rust
    /// #[repr(transparent)]
    /// struct ExprId(u32);
    ///
    /// enum Expr {
    ///     Lit(Literal),
    ///     Add(ExprId, ExprId),
    /// }
    ///
    /// struct ExprArena {
    ///     nodes: Vec<Expr>,
    /// }
    /// ```
    pub RECURSIVE_OWNED_POINTER,
    Deny,
    "types must not own their way back to themselves; use the flat id-addressed form"
}

impl_lint_pass!(WorkflowBoundaries => [
    SINGLE_FIELD_STRUCT_NEEDS_TRANSPARENT_REPR,
    PRIMITIVE_SIGNATURE,
    RECURSION_FORBIDDEN,
    RECURSIVE_OWNED_POINTER,
]);

/// The driver's symbol entry point installs the workspace's compiler-policy
/// passes.
///
/// # Specification
/// - requires: the driver calls this once per compilation, before any pass
///   runs.
/// - ensures: reads the workspace configuration and lists `DYLINT_TOML`, set or
///   unset, among the unit's environment inputs
///   ([`evidence::track_configuration`]); registers every lint this library
///   declares, then registers its pre-expansion and late passes; the attribute
///   collector and the specification pass share one record index.
/// - ensures: registers the evidence recorder and its late writer, sharing one
///   clause index, exactly when the configuration names an
///   `evidence_directory`.
/// - panics: none.
/// - executable: none — registered compiler callbacks are opaque; their
///   execution is observed only when rustc runs the passes.
///
/// # Adequacy
/// - hypothesis: L2 — compiler fixtures load this library and exercise its
///   registered policies through accepted and refused programs.
/// - witness: `tests::ui`
/// - witness: `tests::ui_spec_gates`
/// - witness: `tests::ui_evidence`
/// - witness: `tests::ui_tracking`
#[expect(
    clippy::no_mangle_with_rust_abi,
    reason = "dylint's driver loads `register_lints` by exact symbol name and passes rustc-internal \
              types (`Session`, `LintStore`), so a C ABI is impossible by design"
)]
#[unsafe(no_mangle)]
pub fn register_lints(
    sess: &Session,
    lint_store: &mut LintStore,
)
{
    dylint_linting::init_config(sess);
    evidence::track_configuration(sess);
    let allow_list = non_owning_allow_list();
    let attributes = AttributeIndex::default();
    let collected = attributes.clone();
    let spelling = SpecificationSpelling::default();
    let collected_spelling = spelling.clone();
    let clause_regions = clause_cost::ClauseRegions::default();
    let collected_regions = clause_regions.clone();
    let cost_machinery = cost_shape::Machinery::new(
        clause_regions.clone(),
        Arc::new(repetition::Followed::configured()),
    );
    lint_store.register_lints(&[
        SINGLE_FIELD_STRUCT_NEEDS_TRANSPARENT_REPR,
        PRIMITIVE_SIGNATURE,
        RECURSION_FORBIDDEN,
        RECURSIVE_OWNED_POINTER,
        ADEQUACY_BLOCK_GRAMMAR,
        ADEQUACY_PRESENT,
        MODE_DISPATCH_WILDCARD,
        SPECIFICATION_PRESENT,
        SPEC_ATTRIBUTE_PRESENT,
        SPEC_ATTRIBUTE_UNQUALIFIED,
        clause_cost::SPEC_CLAUSE_TRAVERSAL,
        arithmetic::PRIMITIVE_ARITHMETIC,
        erased_error::ERASED_ERROR_SIGNATURE,
        maybe_shape::MAYBE_SHAPE,
        option_signature::OPTION_SIGNATURE,
        option_field::OPTION_FIELD,
        raw_pointer::RAW_POINTER_THROUGH_REFERENCE,
        safety::UNSAFE_SAFETY_DOCUMENTATION,
        dishonest_answer::DISHONEST_ANSWER,
        presenter_coverage::PRESENTER_COVERAGE,
        mold_coverage::MOLD_COVERAGE,
        doc_shape::MODULE_DOC_HEADING,
        doc_shape::DOC_DECISION_RECORD,
        doc_shape::DOC_ISSUE_REFERENCE,
        doc_shape::MODULE_DOC_BUDGET,
        doc_shape::MODULE_DOC_DUPLICATION,
        doc_shape::DOC_HISTORY_PROSE,
        doc_shape::MODULE_DOC_MEASURE,
        allocation_free_region::ALLOCATION_FREE_REGION,
        allocation_in_repeated_body::ALLOCATION_IN_REPEATED_BODY,
        bucket_per_key::BUCKET_PER_KEY,
        clone_in_loop::CLONE_IN_LOOP,
        collect_read_once::COLLECT_READ_ONCE,
        count_comparison::COUNT_AGAINST_CONSTANT,
        front_shift::FRONT_SHIFT_IN_LOOP,
        linear_search::LINEAR_SEARCH_IN_LOOP,
        reverse_after_build::REVERSE_AFTER_BUILD,
        retain_after_clone::RETAIN_AFTER_CLONE,
        pool_only_threads::POOL_ONLY_THREADS,
        result_static::RESULT_STATIC_NEEDS_A_HOME,
        trait_object::TRAIT_OBJECT,
        std_container::STD_CONTAINER,
        embedded_source::EMBEDDED_SOURCE,
    ]);
    lint_store.register_group(true, answer_totality::GROUP, None, vec![
        LintId::of(dishonest_answer::DISHONEST_ANSWER),
        LintId::of(presenter_coverage::PRESENTER_COVERAGE),
        LintId::of(mold_coverage::MOLD_COVERAGE),
    ]);
    lint_store.register_group(true, doc_shape::GROUP, None, vec![
        LintId::of(doc_shape::MODULE_DOC_HEADING),
        LintId::of(doc_shape::DOC_DECISION_RECORD),
        LintId::of(doc_shape::DOC_ISSUE_REFERENCE),
        LintId::of(doc_shape::MODULE_DOC_BUDGET),
        LintId::of(doc_shape::MODULE_DOC_DUPLICATION),
    ]);
    lint_store.register_pre_expansion_lint_pass(Box::new(|| {
        Box::new(safety::SafetyDocumentation::default())
    }));
    lint_store.register_pre_expansion_lint_pass(Box::new(move || {
        Box::new(AttributeCollector::new(collected.clone()))
    }));
    lint_store
        .register_pre_expansion_lint_pass(Box::new(move || Box::new(collected_spelling.clone())));
    lint_store.register_pre_expansion_lint_pass(Box::new(move || {
        Box::new(clause_cost::ClauseCollector::new(collected_regions.clone()))
    }));
    lint_store.register_late_lint_pass(Box::new(move |_| Box::new(spelling.clone())));
    lint_store.register_late_lint_pass(Box::new(move |_| {
        Box::new(clause_cost::SpecClauseTraversal::new(
            clause_regions.clone(),
        ))
    }));
    lint_store.register_late_lint_pass(Box::new(move |_| {
        Box::new(WorkflowBoundaries::new(allow_list.clone()))
    }));
    lint_store.register_late_lint_pass(Box::new(|_| Box::new(WorkflowAdequacy)));
    lint_store.register_late_lint_pass(Box::new(|_| Box::new(WorkflowJudgement)));
    lint_store.register_late_lint_pass(Box::new(move |_| {
        Box::new(WorkflowSpecification::new(attributes.clone()))
    }));
    lint_store.register_late_lint_pass(Box::new(|_| Box::new(arithmetic::PrimitiveArithmetic)));
    lint_store.register_late_lint_pass(Box::new(|_| Box::new(option_signature::OptionSignature)));
    lint_store
        .register_late_lint_pass(Box::new(|_| Box::new(option_field::OptionField::default())));
    lint_store.register_late_lint_pass(Box::new(|_| Box::new(maybe_shape::MaybeShape)));
    lint_store.register_late_lint_pass(Box::new(|_| {
        Box::new(erased_error::ErasedErrorSignature::default())
    }));
    lint_store.register_late_lint_pass(Box::new(|_| {
        Box::new(raw_pointer::RawPointerThroughReference)
    }));
    lint_store.register_late_lint_pass(Box::new(|tcx| {
        Box::new(dishonest_answer::DishonestAnswer::configured(tcx))
    }));
    lint_store.register_late_lint_pass(Box::new(|tcx| {
        Box::new(trait_object::TraitObject::configured(tcx))
    }));
    lint_store.register_late_lint_pass(Box::new(|tcx| {
        Box::new(std_container::StdContainer::configured(tcx))
    }));
    lint_store.register_late_lint_pass(Box::new(|tcx| {
        Box::new(presenter_coverage::PresenterCoverage::configured(tcx))
    }));
    lint_store.register_late_lint_pass(Box::new(|tcx| {
        Box::new(mold_coverage::MoldCoverage::configured(tcx))
    }));
    lint_store.register_late_lint_pass(Box::new(|tcx| {
        Box::new(doc_shape::DocShape::configured(tcx))
    }));
    let allocated = cost_machinery.clone();
    lint_store.register_late_lint_pass(Box::new(move |_| {
        Box::new(
            allocation_in_repeated_body::AllocationInRepeatedBody::configured(allocated.clone()),
        )
    }));
    lint_store.register_late_lint_pass(Box::new(|_| {
        Box::new(allocation_free_region::AllocationFreeRegion::configured())
    }));
    let cloned = cost_machinery.clone();
    lint_store.register_late_lint_pass(Box::new(move |_| {
        Box::new(clone_in_loop::CloneInLoop::new(cloned.clone()))
    }));
    let bucketed = cost_machinery.clone();
    lint_store.register_late_lint_pass(Box::new(move |_| {
        Box::new(bucket_per_key::BucketPerKey::new(bucketed.clone()))
    }));
    let read_once = cost_machinery.clone();
    lint_store.register_late_lint_pass(Box::new(move |_| {
        Box::new(collect_read_once::CollectReadOnce::new(read_once.clone()))
    }));
    let counted = cost_machinery.clone();
    lint_store.register_late_lint_pass(Box::new(move |_| {
        Box::new(count_comparison::CountAgainstConstant::new(counted.clone()))
    }));
    let shifted = cost_machinery.clone();
    lint_store.register_late_lint_pass(Box::new(move |_| {
        Box::new(front_shift::FrontShiftInLoop::new(shifted.clone()))
    }));
    let searched = cost_machinery.clone();
    lint_store.register_late_lint_pass(Box::new(move |_| {
        Box::new(linear_search::LinearSearchInLoop::new(searched.clone()))
    }));
    let retained = cost_machinery.clone();
    lint_store.register_late_lint_pass(Box::new(move |_| {
        Box::new(retain_after_clone::RetainAfterClone::new(retained.clone()))
    }));
    lint_store.register_late_lint_pass(Box::new(move |_| {
        Box::new(reverse_after_build::ReverseAfterBuild::new(
            cost_machinery.clone(),
        ))
    }));
    lint_store.register_late_lint_pass(Box::new(|_| Box::new(pool_only_threads::PoolOnlyThreads)));
    lint_store.register_late_lint_pass(Box::new(|_| Box::new(result_static::ResultStatic)));
    lint_store.register_late_lint_pass(Box::new(|tcx| {
        Box::new(embedded_source::EmbeddedSource::configured(tcx))
    }));
    if let Maybe::Present(directory) = evidence::evidence_directory() {
        let clause_index = evidence::ClauseIndex::default();
        let attribute_index = evidence::AttributeIndex::default();
        let recorded_clauses = clause_index.clone();
        let recorded_attributes = attribute_index.clone();
        lint_store.register_pre_expansion_lint_pass(Box::new(move || {
            Box::new(evidence::ClauseRecorder::new(
                recorded_clauses.clone(),
                recorded_attributes.clone(),
            ))
        }));
        lint_store.register_late_lint_pass(Box::new(move |_| {
            Box::new(evidence::SpecificationEdges::new(
                clause_index.clone(),
                attribute_index.clone(),
                directory.clone(),
            ))
        }));
    }
}

/// Every member of a recovered call cycle receives this denial.
const RECURSION_MESSAGE: &str = concat!(
    "function participates in a recursive call cycle; recursion is forbidden — write the ",
    "iterative form (worklist, explicit frame stack), or take the owner-approved exception ",
    "(`#[expect(recursion_forbidden, reason = \"...\")]` plus a complete `# Termination` section)",
);

/// Inherited lint state cannot supply item-local exception approval.
const INHERITED_EXPECT_MESSAGE: &str = concat!(
    "recursion exception must be attached to this item: an ",
    "`#[expect(recursion_forbidden, ..)]` on an enclosing module or on the crate root approves ",
    "nothing inside it",
);

/// An exception without a reason lacks its required justification.
const MISSING_REASON_MESSAGE: &str = concat!(
    "recursion exception must state `reason = \"...\"` on its ",
    "`#[expect(recursion_forbidden, ..)]` attribute",
);

/// Exception syntax distinguishes local justification from inherited lint
/// state.
enum ExceptionState
{
    /// No relevant expectation appears on this item or an enclosing scope.
    Absent,
    /// This item carries the expected lint and an explicit reason.
    Approved,
    /// This item names the expected lint without its reason.
    Unreasoned,
    /// An enclosing module or crate supplies the expectation instead of the
    /// item.
    Inherited,
}

/// Each cyclic type receives the ownership-recursion denial.
const OWNING_CYCLE_MESSAGE: &str = concat!(
    "type owns its way back to itself; pointer-linked recursive data is forbidden — the drop glue ",
    "and the derived traversals both recurse over the pointee, and neither is a function the ",
    "call-plane gate can see",
);

/// Ownership repair guidance replaces recursively owned children with
/// identities.
const OWNING_CYCLE_HELP: &str = concat!(
    "use the flat id-addressed form: a child is an index into an arena or interning table, never a ",
    "node linked through `Box`, `Rc`, `Arc`, `Vec`, or any other owning carrier. Outside a ",
    "recursive position `Arc` is the one permitted shared-ownership pointer, for whole values at ",
    "boundaries",
);

/// Per-crate collection and post-walk analysis share one boundary-policy state.
struct WorkflowBoundaries
{
    /// Function definitions collected before whole-crate cycle analysis.
    functions: HashMap<LocalDefId, FunctionNode>,
    /// Caller identity indexes the local edges and argument roots collected
    /// from bodies.
    edges: HashMap<LocalDefId, Vec<CallEdge>>,
    /// Type definitions retain their diagnostic identity until ownership
    /// analysis.
    adts: HashMap<LocalDefId, AdtNode>,
    /// Justified external ownership boundaries constrain generic traversal.
    allow_list: NonOwningAllowList,
    /// The local functions whose signature a function pointer of another
    /// crate fixes, collected at crate start.
    foreign_pointers: signature::ForeignPointers,
}

impl WorkflowBoundaries
{
    /// Configuration admission precedes collection of the crate's functions and
    /// types.
    ///
    /// # Specification
    /// trivial.
    fn new(allow_list: NonOwningAllowList) -> Self
    {
        Self {
            functions: HashMap::new(),
            edges: HashMap::new(),
            adts: HashMap::new(),
            allow_list,
            foreign_pointers: signature::ForeignPointers::default(),
        }
    }
}

impl<'tcx> LateLintPass<'tcx> for WorkflowBoundaries
{
    /// Collect the functions whose signature a foreign pointer fixes, before
    /// any function is read.
    ///
    /// # Specification
    /// trivial.
    fn check_crate(
        &mut self,
        cx: &LateContext<'tcx>,
    )
    {
        self.foreign_pointers = signature::ForeignPointers::collect(cx);
    }

    /// Layout checks and whole-crate type collection share the authored item
    /// boundary.
    ///
    /// # Specification
    /// - ensures: reports a source-authored struct outside a derived or
    ///   attribute-macro expansion, with exactly one field and no transparent
    ///   representation, and records every struct, enum and union for the
    ///   ownership graph built at crate end.
    /// - panics: none.
    ///
    /// # Adequacy
    /// - hypothesis: L2 — compiler fixtures contrast accepted and refused forms
    ///   through their observable diagnostics.
    /// - witness: `tests::ui`
    #[spec(ensures: |_| !matches!(item.kind, ItemKind::Struct(..) | ItemKind::Enum(..) | ItemKind::Union(..))
        || self.adts.get(&item.owner_id.def_id).is_some_and(|node| node.hir_id == item.hir_id()
            && node.span == item.kind.ident().map_or(item.span, |ident| ident.span)
            && node.path == cx.tcx.def_path_str(item.owner_id.def_id.to_def_id())))]
    fn check_item(
        &mut self,
        cx: &LateContext<'tcx>,
        item: &'tcx Item<'tcx>,
    )
    {
        if let ItemKind::Struct(_, _, ref variant_data) = item.kind
            && name_authored(cx, item.owner_id.def_id).0
            && !matches!(
                item.span.ctxt().outer_expn_data().kind,
                ExpnKind::Macro(MacroKind::Derive | MacroKind::Attr, _)
            )
            && variant_data.fields().len() == 1_usize
            && !has_transparent_repr(cx, item).0
        {
            span_lint(
                cx,
                SINGLE_FIELD_STRUCT_NEEDS_TRANSPARENT_REPR,
                item.kind.ident().map_or(item.span, |ident| ident.span),
                "single-field struct must declare #[repr(transparent)]",
            );
        }

        if matches!(
            item.kind,
            ItemKind::Struct(..) | ItemKind::Enum(..) | ItemKind::Union(..)
        ) {
            let def_id = item.owner_id.def_id;
            self.adts.insert(def_id, AdtNode {
                hir_id: item.hir_id(),
                span: item.kind.ident().map_or(item.span, |ident| ident.span),
                path: cx.tcx.def_path_str(def_id.to_def_id()),
            });
        }
    }

    /// Signature inspection retains the function and call data needed after
    /// traversal.
    ///
    /// # Specification
    /// - ensures: checks the declaration unless the function implements a
    ///   non-local trait, a function pointer of another crate fixes its
    ///   signature, or its name is not the workspace's own, and records the
    ///   function's node and outgoing call edges for the recursion search at
    ///   crate end; a closure is neither checked nor recorded.
    /// - panics: none.
    ///
    /// # Adequacy
    /// - hypothesis: L2 — compiler fixtures contrast accepted and refused forms
    ///   through their observable diagnostics.
    /// - witness: `tests::ui`
    #[spec(ensures: |_| matches!(fn_kind, FnKind::Closure) || self.functions.get(&def_id).is_some_and(|node| {
        node.body_hir_id == body.value.hir_id && node.span == span && node.input_bindings == parameter_binding_ids(body)
    }))]
    fn check_fn(
        &mut self,
        cx: &LateContext<'tcx>,
        fn_kind: FnKind<'tcx>,
        fn_decl: &'tcx FnDecl<'tcx>,
        body: &'tcx Body<'tcx>,
        span: Span,
        def_id: LocalDefId,
    )
    {
        if matches!(fn_kind, FnKind::Closure) {
            return;
        }

        if !implements_non_local_trait(cx, def_id).0
            && !self.foreign_pointers.fixes(def_id).0
            && name_authored(cx, def_id).0
        {
            let semantic_sig = cx
                .tcx
                .fn_sig(def_id)
                .instantiate_identity()
                .skip_norm_wip()
                .skip_binder();
            check_fn_decl(cx, fn_decl, semantic_sig);
        }

        self.functions.insert(def_id, FunctionNode {
            span,
            path: cx.tcx.def_path_str(def_id.to_def_id()),
            body_hir_id: body.value.hir_id,
            input_bindings: parameter_binding_ids(body),
        });
        self.edges.insert(def_id, local_call_edges(cx, body.value));
    }

    /// Body-free trait methods still own their authored signature boundary.
    ///
    /// # Specification
    /// - ensures: checks the declaration of a method declared without a body
    ///   whose name is the workspace's own; a provided one reaches `check_fn`
    ///   instead.
    /// - panics: none.
    /// - executable: none — rustc emits diagnostics without a queryable
    ///   per-call diagnostic result.
    ///
    /// # Adequacy
    /// - hypothesis: L2 — compiler fixtures contrast accepted and refused forms
    ///   through their observable diagnostics.
    /// - witness: `tests::ui`
    fn check_trait_item(
        &mut self,
        cx: &LateContext<'tcx>,
        trait_item: &'tcx TraitItem<'tcx>,
    )
    {
        if let TraitItemKind::Fn(fn_sig, TraitFn::Required(_)) = trait_item.kind
            && name_authored(cx, trait_item.owner_id.def_id).0
        {
            let semantic_sig = cx
                .tcx
                .fn_sig(trait_item.owner_id.def_id)
                .instantiate_identity()
                .skip_norm_wip()
                .skip_binder();
            check_fn_decl(cx, fn_sig.decl, semantic_sig);
        }
    }

    /// Foreign function declarations still expose an authored signature.
    ///
    /// # Specification
    /// - ensures: checks the declaration of a foreign function whose name is
    ///   the workspace's own, and ignores every other foreign item kind.
    /// - panics: none.
    /// - executable: none — rustc emits diagnostics without a queryable
    ///   per-call diagnostic result.
    ///
    /// # Adequacy
    /// - hypothesis: L2 — compiler fixtures contrast accepted and refused forms
    ///   through their observable diagnostics.
    /// - witness: `tests::ui`
    fn check_foreign_item(
        &mut self,
        cx: &LateContext<'tcx>,
        item: &'tcx ForeignItem<'tcx>,
    )
    {
        if let ForeignItemKind::Fn(fn_sig, ..) = item.kind
            && name_authored(cx, item.owner_id.def_id).0
        {
            let semantic_sig = cx
                .tcx
                .fn_sig(item.owner_id.def_id)
                .instantiate_identity()
                .skip_norm_wip()
                .skip_binder();
            check_fn_decl(cx, fn_sig.decl, semantic_sig);
        }
    }

    /// Whole-crate findings are determined after all relevant declarations have
    /// been collected.
    ///
    /// # Specification
    /// - requires: the item walk has recorded every crate-local function, call
    ///   edge and ADT.
    /// - ensures: reports each refused allow-list entry, each ADT on an
    ///   ownership cycle with the cycle rendered, and each member of a
    ///   recursive call component, following an approved exception with its
    ///   termination defect where the specification does not hold.
    /// - panics: none.
    /// - executable: none — rustc emits diagnostics without a queryable
    ///   per-call diagnostic result.
    ///
    /// # Adequacy
    /// - hypothesis: L2 — compiler fixtures contrast accepted and refused forms
    ///   through their observable diagnostics.
    /// - witness: `tests::ui`
    fn check_crate_post(
        &mut self,
        cx: &LateContext<'tcx>,
    )
    {
        for defect in self.allow_list.defects() {
            span_lint(
                cx,
                RECURSIVE_OWNED_POINTER,
                cx.tcx.def_span(CRATE_HIR_ID.owner.def_id),
                defect.clone(),
            );
        }
        for denial in owning_cycles(cx, &self.adts, &self.allow_list) {
            let Some(node) = self.adts.get(&denial.adt)
            else {
                continue;
            };
            let cycle = denial.cycle;
            span_lint_hir_and_then(
                cx,
                RECURSIVE_OWNED_POINTER,
                node.hir_id,
                node.span,
                OWNING_CYCLE_MESSAGE,
                |diag| {
                    diag.note(format!("ownership cycle: {cycle}"));
                    diag.help(OWNING_CYCLE_HELP);
                },
            );
        }

        let components = recursive_sccs(&self.functions, &self.edges);
        let mut denials: Vec<(LocalDefId, &[LocalDefId])> = Vec::new();
        for component in &components {
            for def_id in component {
                denials.push((*def_id, component.as_slice()));
            }
        }
        denials
            .sort_by_key(|&(def_id, _)| self.functions.get(&def_id).map(|node| node.path.clone()));

        for (def_id, component) in denials {
            let Some(node) = self.functions.get(&def_id)
            else {
                continue;
            };
            let hir_id = cx.tcx.local_def_id_to_hir_id(def_id);
            let report_span = reportable_span(cx, def_id, node.span);

            // The denial also fulfills an item-local expectation. Omitting it
            // for an excepted item would instead leave that
            // expectation unfulfilled.
            span_lint_hir(
                cx,
                RECURSION_FORBIDDEN,
                hir_id,
                report_span,
                RECURSION_MESSAGE,
            );

            let message = match exception_state(cx, hir_id) {
                ExceptionState::Absent => continue,
                ExceptionState::Inherited => DiagnosticText::from(INHERITED_EXPECT_MESSAGE),
                ExceptionState::Unreasoned => DiagnosticText::from(MISSING_REASON_MESSAGE),
                ExceptionState::Approved => {
                    match termination_defect(cx, def_id, component, &self.functions, &self.edges) {
                        quenchant_shape::shape::Maybe::Present(defect) => defect.message(),
                        quenchant_shape::shape::Maybe::Absent(_) => continue,
                    }
                },
            };

            // Crate-root lint state prevents the item's expectation from hiding
            // an invalid exception.
            span_lint_hir(
                cx,
                RECURSION_FORBIDDEN,
                CRATE_HIR_ID,
                report_span,
                message.0,
            );
        }
    }
}

/// Diagnostic anchoring must survive macro provenance filtering.
///
/// # Specification
/// - requires: `def_id` is a crate-local function, and `item_span` is its
///   whole-item span.
/// - ensures: returns `item_span` unless that span sits inside a macro rustc
///   treats as external, in which case it returns the function's own name span,
///   falling back to `item_span` if the name has none.
/// - provides: the reporting span of [`RECURSION_FORBIDDEN`], the one gate here
///   that reports at a whole item rather than at a piece of the author's own
///   syntax.
/// - panics: none.
///
/// # Why the fallback exists
///
/// Rustc suppresses diagnostics whose primary span belongs to an external
/// macro, including attribute macros defined locally. Such a macro can own the
/// whole-item span while preserving the authored name token. Re-anchoring to
/// that name keeps the diagnostic visible across specification expansion.
///
/// # Adequacy
/// - hypothesis: L3 — the UI matrix separates an ordinary recursive function
///   (reported at the whole item) from a specification-expanded one (reported
///   at its name), both in a denied and in an owner-approved position.
/// - witness: `tests::ui`
/// - witness: `tests::ui_specifications`
#[spec(ensures: |output| output == if item_span.in_external_macro(cx.tcx.sess.source_map()) { cx.tcx.def_ident_span(def_id).unwrap_or(item_span) } else { item_span })]
fn reportable_span(
    cx: &LateContext<'_>,
    def_id: LocalDefId,
    item_span: Span,
) -> Span
{
    if !item_span.in_external_macro(cx.tcx.sess.source_map()) {
        return item_span;
    }
    cx.tcx.def_ident_span(def_id).unwrap_or(item_span)
}

/// An explicit transparent representation satisfies the one-field layout
/// requirement.
///
/// # Specification
/// - ensures: answers affirmatively exactly when one of the item's own `repr`
///   attributes declares the transparent representation.
/// - panics: none.
///
/// # Adequacy
/// - hypothesis: L2 — compiler fixtures contrast accepted and refused forms
///   through their observable diagnostics.
/// - witness: `tests::ui`
#[spec(ensures: |output| output.0 == {
    let attrs = cx.tcx.hir_attrs(item.hir_id());
    find_attr!(attrs, Repr { reprs, .. } if reprs.iter().any(|&(repr, _)| repr == ReprAttr::ReprTransparent))
})]
fn has_transparent_repr(
    cx: &LateContext<'_>,
    item: &Item<'_>,
) -> TransparentReprDeclared
{
    let attrs = cx.tcx.hir_attrs(item.hir_id());
    TransparentReprDeclared(
        find_attr!(attrs, Repr { reprs, .. } if reprs.iter().any(|&(repr, _)| repr == ReprAttr::ReprTransparent)),
    )
}

/// Foreign trait identity determines whether the trait owns the required
/// signature shape.
///
/// # Specification
/// - ensures: answers affirmatively exactly when the function implements a
///   trait whose definition is outside this crate.
/// - provides: the one signature exception that the primitive rule and the
///   trait-object rule admit.
/// - panics: none.
///
/// # Adequacy
/// - hypothesis: L2 — compiler fixtures contrast accepted and refused forms
///   through their observable diagnostics.
/// - witness: `tests::ui`
#[spec(ensures: |output| output.0 == trait_ref_of_method(cx, OwnerId { def_id }).and_then(|reference| reference.trait_def_id()).is_some_and(|id| !id.is_local()))]
pub(crate) fn implements_non_local_trait(
    cx: &LateContext<'_>,
    def_id: LocalDefId,
) -> NonLocalTraitImpl
{
    NonLocalTraitImpl(
        trait_ref_of_method(cx, OwnerId { def_id }).is_some_and(|trait_ref| {
            trait_ref
                .trait_def_id()
                .is_some_and(|trait_def_id| !trait_def_id.is_local())
        }),
    )
}

/// Item-local reasoned expectations are distinguished from missing and
/// inherited ones.
///
/// # Specification
/// - requires: `hir_id` identifies a crate-local function item.
/// - ensures: reports [`ExceptionState::Approved`] exactly when an `expect`
///   attribute carrying a `reason` sits on the item itself. Lint levels are
///   inherited, so the nearest level for [`RECURSION_FORBIDDEN`] may come from
///   an enclosing module or the crate root; that is reported as
///   [`ExceptionState::Inherited`] rather than treated as approval.
/// - provides: the gate on whether the `# Termination` specification is checked
///   at all.
/// - panics: none.
///
/// # Adequacy
/// - hypothesis: L3 — the UI matrix separates an item-level expectation, an
///   expectation on the enclosing module, an expectation without a reason, and
///   no expectation at all.
/// - witness: `tests::ui`
#[spec(ensures: |output| {
    let level = cx.tcx.lint_level_spec_at_node(RECURSION_FORBIDDEN, hir_id);
    match (level.level(), level.src) {
        (Level::Expect, LintLevelSource::Node { reason, span, .. }) if expectation_on_item(cx, hir_id, span).0 => if reason.is_some() { matches!(output, ExceptionState::Approved) } else { matches!(output, ExceptionState::Unreasoned) },
        (Level::Expect, _) => matches!(output, ExceptionState::Inherited),
        _ => matches!(output, ExceptionState::Absent),
    }
})]
fn exception_state(
    cx: &LateContext<'_>,
    hir_id: HirId,
) -> ExceptionState
{
    let level_and_source = cx.tcx.lint_level_spec_at_node(RECURSION_FORBIDDEN, hir_id);
    if !matches!(level_and_source.level(), Level::Expect) {
        return ExceptionState::Absent;
    }
    let LintLevelSource::Node { reason, span, .. } = level_and_source.src
    else {
        return ExceptionState::Inherited;
    };
    if !expectation_on_item(cx, hir_id, span).0 {
        return ExceptionState::Inherited;
    }
    if reason.is_none() {
        return ExceptionState::Unreasoned;
    }
    ExceptionState::Approved
}

/// Attribute-span ownership determines whether exception syntax belongs to this
/// item.
///
/// # Specification
/// - requires: `span` is the source of a resolved lint level, and `hir_id`
///   identifies the item the level was resolved at.
/// - ensures: answers affirmatively exactly when one of the item's own `expect`
///   attributes encloses `span`, which distinguishes an attribute written on
///   the item from one inherited through the HIR ancestry. No other attribute
///   is read, so a parsed attribute such as `#[inline]`, which has no span,
///   passes.
/// - provides: the item-level requirement of the recursion exception.
/// - panics: none.
///
/// # Adequacy
/// - hypothesis: L2 — compiler fixtures contrast accepted and refused forms
///   through their observable diagnostics; a function with `#[inline]` under a
///   module's expectation is refused, not a compiler panic.
/// - witness: `tests::ui`
#[spec(ensures: |output| output.0 == cx.tcx.hir_attrs(hir_id).iter().any(|attribute| attribute.has_name(sym::expect) && attribute.span().contains(span)))]
fn expectation_on_item(
    cx: &LateContext<'_>,
    hir_id: HirId,
    span: Span,
) -> ExpectationOnItem
{
    ExpectationOnItem(
        cx.tcx
            .hir_attrs(hir_id)
            .iter()
            .any(|attribute| attribute.has_name(sym::expect) && attribute.span().contains(span)),
    )
}

#[cfg(test)]
mod tests
{
    use anodized::spec;

    /// Configuration witnesses distinguish a justified non-owning boundary from
    /// an unjustified entry that must remain owning.
    const ALLOW_LIST: &str = r#"
[quenchant-dylints]
non_owning_generics = [
  { path = "std::ptr::NonNull", justification = "holds a raw pointer; its drop never touches the pointee" },
  { path = "std::vec::Vec" },
]
"#;

    #[test]
    fn ui()
    {
        dylint_testing::ui_test(env!("CARGO_CRATE_NAME"), "ui");
    }

    #[test]
    fn ui_config()
    {
        dylint_testing::ui::Test::src_base(env!("CARGO_CRATE_NAME"), "ui_config")
            .dylint_toml(ALLOW_LIST)
            .run();
    }

    /// The answer-totality tables the accepted fixtures are checked against,
    /// read from their directory's builder source; a rule source is relative
    /// to the compiler's working directory, here the package's.
    const ACCEPTED_TABLES: &str = r#"
[quenchant-dylints]
dishonest_constructors = ["dishonest_answer::Former::Unreadable", "dishonest_answer::Unreadable"]
dishonest_spellings = [{ text = "?", crates = ["dishonest_answer"] }]
presenters = [
  { enum = "presenter_coverage::Node", functions = ["presenter_coverage::Walker::visit", "presenter_coverage::Walker::form"] },
]

[quenchant-dylints.productions]
marker = "mold_coverage::spells"
argument = 0
rule_constructor = "RuleName"
rule_sources = ["ui_answer_totality/auxiliary/rules.rs"]
unproduced = [{ rule = "shebang", reason = "a printer writes terms; a shebang is no term" }]
"#;

    /// The answer-totality tables the refused fixtures are checked against:
    /// every table carries an entry it refuses.
    const REFUSED_TABLES: &str = r#"
[quenchant-dylints]
dishonest_constructors = [
  "dishonest_answer::Former::Unreadable",
  "dishonest_answer::Former::Unknown",
  "dishonest_answer::Unreadable",
  "dishonest_answer::Placeholder",
  "dishonest_answer::Former::Unreadabel",
]
dishonest_spellings = [{ text = "?", crates = ["dishonest_answer"] }, { crates = ["dishonest_answer"] }]
presenters = [
  { enum = "presenter_coverage::Node", functions = ["presenter_coverage::Walker::visit", "presenter_coverage::Walker::form"] },
  { enum = "presenter_coverage::Node", functions = ["presenter_coverage::Walker::missing"] },
]

[quenchant-dylints.productions]
marker = "mold_coverage::Spells"
argument = 0
rule_constructor = "RuleName"
rule_sources = [
  "ui_answer_totality_refused/auxiliary/rules.rs",
  "ui_answer_totality_refused/auxiliary/missing.rs",
]
unproduced = [
  { rule = "shebang", reason = "a printer writes terms; a shebang is no term" },
  { rule = "unit_type", reason = "stale: a production names it" },
  { rule = "gone_type", reason = "stale: no builder defines it" },
  { rule = "record_type" },
]
"#;

    #[test]
    fn ui_answer_totality()
    {
        dylint_testing::ui::Test::src_base(env!("CARGO_CRATE_NAME"), "ui_answer_totality")
            .rustc_flags(["--edition=2024", "-Dunknown-lints"])
            .dylint_toml(ACCEPTED_TABLES)
            .run();
    }

    #[test]
    fn ui_answer_totality_refused()
    {
        dylint_testing::ui::Test::src_base(env!("CARGO_CRATE_NAME"), "ui_answer_totality_refused")
            .rustc_flags(["--edition=2024", "-Dunknown-lints"])
            .dylint_toml(REFUSED_TABLES)
            .run();
    }

    #[test]
    fn ui_arithmetic()
    {
        let mut flags = fixture_extern_flags();
        flags.extend([
            "-Dunknown-lints".to_owned(),
            "-Dprimitive_arithmetic".to_owned(),
            "-Doption_signature".to_owned(),
            "-Aprimitive_signature".to_owned(),
            "-Aspecification_present".to_owned(),
            "-Adead_code".to_owned(),
        ]);
        dylint_testing::ui::Test::src_base(env!("CARGO_CRATE_NAME"), "ui_arithmetic")
            .rustc_flags(flags)
            .run();
    }

    #[test]
    fn ui_options()
    {
        let mut flags = fixture_extern_flags();
        flags.extend([
            "-Dunknown-lints".to_owned(),
            "-Doption_signature".to_owned(),
            "-Doption_field".to_owned(),
            "-Aprimitive_signature".to_owned(),
            "-Aspecification_present".to_owned(),
            "-Adead_code".to_owned(),
        ]);
        let target = std::env::current_exe()
            .expect("the test executable has a path")
            .parent()
            .expect("the test executable lives in a directory")
            .join("ui-options-identity");
        std::fs::create_dir_all(&target).expect("the identity artifact directory is writable");
        for alias in ["foreign_shape", "unmarked_shape"] {
            let library = target.join(format!("lib{alias}.rlib"));
            let output = std::process::Command::new("rustc")
                .current_dir(env!("CARGO_MANIFEST_DIR"))
                .arg(format!("ui_options/auxiliary/{alias}.rs"))
                .args([
                    "--edition=2024",
                    "--crate-type=rlib",
                    "--crate-name=quenchant_shape",
                ])
                .arg(format!("-Cmetadata={alias}"))
                .arg("-o")
                .arg(&library)
                .output()
                .expect("the selected compiler can build a same-name dependency");
            assert!(
                output.status.success(),
                "same-name dependency build failed: {}",
                String::from_utf8_lossy(&output.stderr)
            );
            flags.extend([
                "--extern".to_owned(),
                format!("{alias}={}", library.display()),
            ]);
        }
        dylint_testing::ui::Test::src_base(env!("CARGO_CRATE_NAME"), "ui_options")
            .rustc_flags(flags)
            .run();
    }

    #[test]
    fn ui_shapes()
    {
        let mut flags = fixture_extern_flags();
        flags.extend([
            "-Dunknown-lints".to_owned(),
            "-Aprimitive_signature".to_owned(),
            "-Aspecification_present".to_owned(),
            "-Adead_code".to_owned(),
        ]);
        dylint_testing::ui::Test::src_base(env!("CARGO_CRATE_NAME"), "ui_shapes")
            .rustc_flags(flags)
            .run();
    }

    #[test]
    fn ui_spec_gates()
    {
        let mut flags = fixture_extern_flags();
        flags.push("-Dunknown-lints".to_owned());
        dylint_testing::ui::Test::src_base(env!("CARGO_CRATE_NAME"), "ui_spec_gates")
            .rustc_flags(flags)
            .run();
    }

    #[test]
    fn ui_spec_cost()
    {
        let mut flags = fixture_extern_flags();
        // Followed bodies are read from metadata; the policy invocation
        // builds every crate this way.
        flags.extend(
            ["-Dunknown-lints", "-Zalways-encode-mir", "-Zinline-mir=no"].map(str::to_owned),
        );
        dylint_testing::ui::Test::src_base(env!("CARGO_CRATE_NAME"), "ui_spec_cost")
            .rustc_flags(flags)
            .run();
    }

    /// The evidence records of each fixture equal their pinned expectation.
    #[test]
    fn ui_evidence()
    {
        let records = std::env::current_exe()
            .expect("the running test binary has a path on disk")
            .parent()
            .and_then(std::path::Path::parent)
            .and_then(std::path::Path::parent)
            .expect("the test binary lives in a Cargo target directory")
            .join("ui-evidence-records");
        if records.exists() {
            std::fs::remove_dir_all(&records).expect("a stale record directory can be removed");
        }
        let mut flags = fixture_extern_flags();
        flags.push("-Dunknown-lints".to_owned());
        dylint_testing::ui::Test::src_base(env!("CARGO_CRATE_NAME"), "ui_evidence")
            .rustc_flags(flags)
            .dylint_toml(format!(
                "[quenchant-dylints]\nevidence_directory = \"{}\"\n",
                records.display()
            ))
            .run();
        let fixtures = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("ui_evidence");
        let written: Vec<std::path::PathBuf> = std::fs::read_dir(&records)
            .expect("the evidence pass wrote its record directory")
            .map(|entry| entry.expect("a record entry is readable").path())
            .collect();
        for fixture in ["aliased", "edges", "foreign", "tags", "uses"] {
            let marker = format!("ui_evidence_{fixture}_rs.");
            let matching: Vec<&std::path::PathBuf> = written
                .iter()
                .filter(|path| path.to_string_lossy().contains(&marker))
                .collect();
            let &[record] = matching.as_slice()
            else {
                panic!("one record names the {fixture} fixture: {written:?}");
            };
            let actual = std::fs::read_to_string(record).expect("the record is readable");
            let expected = std::fs::read_to_string(fixtures.join(format!("{fixture}.jsonl")))
                .expect("the pinned record is readable");
            assert_eq!(
                actual, expected,
                "the {fixture} fixture's record matches its pinned expectation"
            );
        }
    }

    /// The refused fixture's literals are reported, the accepted fixture's
    /// are not, and the list each unit writes names the inline sources that
    /// reach the configured type and no source read from a file.
    #[test]
    fn ui_embedded_source()
    {
        let lists = std::env::current_exe()
            .expect("the running test binary has a path on disk")
            .parent()
            .and_then(std::path::Path::parent)
            .and_then(std::path::Path::parent)
            .expect("the test binary lives in a Cargo target directory")
            .join("ui-embedded-sources");
        if lists.exists() {
            std::fs::remove_dir_all(&lists).expect("a stale list directory can be removed");
        }
        dylint_testing::ui::Test::src_base(env!("CARGO_CRATE_NAME"), "ui_embedded_source")
            .rustc_flags(
                [
                    "--edition=2024",
                    "-Dunknown-lints",
                    "-Zalways-encode-mir",
                    "-Zinline-mir=no",
                    "-Aprimitive_signature",
                    "-Aspecification_present",
                ]
                .map(str::to_owned),
            )
            .dylint_toml(format!(
                "[quenchant-dylints.embedded_source]\ntypes = [\"sources::SourceText\"]\nextension = \"gandr\"\ndirectory = \"{}\"\n",
                lists.display()
            ))
            .run();
        let fixtures = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("ui_embedded_source");
        let written: Vec<std::path::PathBuf> = std::fs::read_dir(&lists)
            .expect("the rule wrote its list directory")
            .map(|entry| entry.expect("a list entry is readable").path())
            .collect();
        for fixture in ["accepted", "refused"] {
            let marker = format!("ui_embedded_source_{fixture}_rs.");
            let matching: Vec<&std::path::PathBuf> = written
                .iter()
                .filter(|path| path.to_string_lossy().contains(&marker))
                .collect();
            let &[list] = matching.as_slice()
            else {
                panic!("one list names the {fixture} fixture: {written:?}");
            };
            let actual = std::fs::read_to_string(list).expect("the list is readable");
            let expected = std::fs::read_to_string(fixtures.join(format!("{fixture}.jsonl")))
                .expect("the pinned list is readable");
            assert_eq!(
                actual, expected,
                "the {fixture} fixture's list matches its pinned expectation"
            );
        }
    }

    /// A unit linted without `DYLINT_TOML` lists the variable, unset, among
    /// its environment inputs, so a later run that sets it lints the unit
    /// again. The test process inherits no Dylint configuration variable.
    #[test]
    fn ui_tracking()
    {
        let dep_info = std::env::current_exe()
            .expect("the running test binary has a path on disk")
            .parent()
            .expect("the test binary lives in a directory")
            .join("ui-tracking.d");
        if dep_info.exists() {
            std::fs::remove_file(&dep_info).expect("a stale dep-info file can be removed");
        }
        let mut flags = fixture_extern_flags();
        flags.extend([
            "-Dunknown-lints".to_owned(),
            format!("--emit=dep-info={}", dep_info.display()),
        ]);
        dylint_testing::ui::Test::src_base(env!("CARGO_CRATE_NAME"), "ui_tracking")
            .rustc_flags(flags)
            .run();
        let written =
            std::fs::read_to_string(&dep_info).expect("rustc wrote the requested dep-info");
        assert!(
            written.lines().any(|line| line == "# env-dep:DYLINT_TOML"),
            "the dep-info lists the configuration variable as unset: {written}"
        );
    }

    #[test]
    fn ui_specifications()
    {
        dylint_testing::ui::Test::src_base(env!("CARGO_CRATE_NAME"), "ui_specifications")
            .rustc_flags(fixture_extern_flags())
            .run();
    }

    #[test]
    fn ui_safety()
    {
        let mut flags = fixture_extern_flags();
        flags.extend([
            "-Dunsafe_safety_documentation".to_owned(),
            "-Aspecification_present".to_owned(),
            "-Aprimitive_signature".to_owned(),
        ]);
        dylint_testing::ui::Test::src_base(env!("CARGO_CRATE_NAME"), "ui_safety")
            .rustc_flags(flags)
            .run();
    }

    #[test]
    fn ui_signatures()
    {
        let mut flags = fixture_extern_flags();
        flags.extend([
            "-Dunknown-lints".to_owned(),
            "-Dprimitive_signature".to_owned(),
            "-Aspecification_present".to_owned(),
            "-Aunsafe_safety_documentation".to_owned(),
            "-Asingle_field_struct_needs_transparent_repr".to_owned(),
        ]);
        dylint_testing::ui::Test::src_base(env!("CARGO_CRATE_NAME"), "ui_signatures")
            .rustc_flags(flags)
            .run();
    }

    #[test]
    fn ui_pointers()
    {
        dylint_testing::ui::Test::src_base(env!("CARGO_CRATE_NAME"), "ui_pointers")
            .rustc_flags([
                "--edition=2024",
                "-Dunknown-lints",
                "-Draw_pointer_through_reference",
                "-Aprimitive_signature",
                "-Aspecification_present",
            ])
            .run();
    }

    /// The shape refusals run as their group; the duplication fixture names a
    /// README directory of its own through `rustc-env`, the history and
    /// measure fixtures select their reports themselves, and the
    /// test-compilation fixture compiles with `--test`.
    #[test]
    fn ui_doc_shape()
    {
        dylint_testing::ui::Test::src_base(env!("CARGO_CRATE_NAME"), "ui_doc_shape")
            .rustc_flags([
                "--edition=2024",
                "-Dunknown-lints",
                "-Drustdoc_shape",
                "-Aprimitive_signature",
                "-Aspecification_present",
            ])
            .run();
    }

    /// The cost fixtures whose repetitions the machinery follows over calls;
    /// the other fixtures of the directory are not named.
    const COST_SHAPE: &str = r#"
[quenchant-dylints]
repeated_call_crates = ["repeated_body*", "site_*"]
"#;

    #[test]
    fn ui_cost_shape()
    {
        let mut flags = fixture_extern_flags();
        flags.extend(
            [
                "-Dunknown-lints",
                "-Dallocation_free_region",
                "-Dallocation_in_repeated_body",
                "-Dbucket_per_key",
                "-Dclone_in_loop",
                "-Dcollect_read_once",
                "-Dcount_against_constant",
                "-Dfront_shift_in_loop",
                "-Dlinear_search_in_loop",
                "-Dretain_after_clone",
                "-Dreverse_after_build",
                "-Aprimitive_signature",
                "-Asingle_field_struct_needs_transparent_repr",
                "-Aspecification_present",
            ]
            .map(str::to_owned),
        );
        dylint_testing::ui::Test::src_base(env!("CARGO_CRATE_NAME"), "ui_cost_shape")
            .rustc_flags(flags)
            .dylint_toml(COST_SHAPE)
            .run();
    }

    /// The pool rule's flags: the fixture libraries, the rule denied and the
    /// unrelated signature rules allowed.
    ///
    /// # Specification
    /// - ensures: [`fixture_extern_flags`] followed by `-Dpool_only_threads`,
    ///   unknown lints denied and the signature and specification rules
    ///   allowed.
    /// - panics: as [`fixture_extern_flags`].
    ///
    /// # Adequacy
    /// - hypothesis: L3 — the fixtures link the real rayon and see only the
    ///   pool rule's findings.
    /// - witness: `tests::ui_pool_threads`
    /// - witness: `tests::ui_pool_threads_test_target`
    #[spec(ensures: |output| output.iter().any(|flag| flag == "-Dpool_only_threads"))]
    fn pool_threads_flags() -> Vec<String>
    {
        let mut flags = fixture_extern_flags();
        flags.extend(
            [
                "-Dunknown-lints",
                "-Dpool_only_threads",
                "-Aprimitive_signature",
                "-Asingle_field_struct_needs_transparent_repr",
                "-Aspecification_present",
            ]
            .map(str::to_owned),
        );
        flags
    }

    #[test]
    fn ui_pool_threads()
    {
        dylint_testing::ui::Test::src_base(env!("CARGO_CRATE_NAME"), "ui_pool_threads")
            .rustc_flags(pool_threads_flags())
            .run();
    }

    #[test]
    fn ui_pool_threads_test_target()
    {
        let mut flags = pool_threads_flags();
        flags.push("--test".to_owned());
        dylint_testing::ui::Test::src_base(env!("CARGO_CRATE_NAME"), "ui_pool_threads_test_target")
            .rustc_flags(flags)
            .run();
    }

    #[test]
    fn ui_result_static()
    {
        let mut flags = fixture_extern_flags();
        flags.extend(
            [
                "-Dunknown-lints",
                "-Dresult_static_needs_a_home",
                "-Aprimitive_signature",
                "-Asingle_field_struct_needs_transparent_repr",
                "-Aspecification_present",
            ]
            .map(str::to_owned),
        );
        dylint_testing::ui::Test::src_base(env!("CARGO_CRATE_NAME"), "ui_result_static")
            .rustc_flags(flags)
            .run();
    }

    /// The classes `Error` and `Fn`, by the paths that `core` gives them.
    const OBJECT_CLASSES: &str = r#"
[quenchant-dylints]
trait_object_classes = ["core::error::Error", "core::ops::Fn"]
"#;

    /// The class that takes every trait object.
    const EVERY_CLASS: &str = r#"
[quenchant-dylints]
trait_object_classes = ["*"]
"#;

    /// A number, an empty entry and a trait of the fixture crate that does not
    /// exist, beside the fixture's own trait.
    const REFUSED_CLASSES: &str = r#"
[quenchant-dylints]
trait_object_classes = [1, "", "refused::Missing", "refused::Shape"]
"#;

    /// The trait-object rule's flags: unknown lints denied and the unrelated
    /// signature, error and specification rules allowed.
    ///
    /// # Specification
    /// - ensures: the 2024 edition, `-Dunknown-lints`, and the primitive
    ///   signature, transparent representation, erased error and specification
    ///   rules allowed.
    /// - panics: none.
    ///
    /// # Adequacy
    /// - hypothesis: L2 — the fixtures see only the trait-object rule's
    ///   findings.
    /// - witness: `tests::ui_trait_object`
    /// - witness: `tests::ui_trait_object_every`
    /// - witness: `tests::ui_trait_object_refused`
    /// - witness: `tests::ui_trait_object_test_target`
    #[spec(ensures: |output| output.iter().any(|flag| flag == "-Dunknown-lints"))]
    fn trait_object_flags() -> Vec<String>
    {
        [
            "--edition=2024",
            "-Dunknown-lints",
            "-Aprimitive_signature",
            "-Asingle_field_struct_needs_transparent_repr",
            "-Aerased_error_signature",
            "-Aspecification_present",
        ]
        .map(str::to_owned)
        .to_vec()
    }

    #[test]
    fn ui_trait_object()
    {
        dylint_testing::ui::Test::src_base(env!("CARGO_CRATE_NAME"), "ui_trait_object")
            .rustc_flags(trait_object_flags())
            .dylint_toml(OBJECT_CLASSES)
            .run();
    }

    #[test]
    fn ui_trait_object_specified()
    {
        let mut flags = fixture_extern_flags();
        flags.extend(
            trait_object_flags()
                .into_iter()
                .filter(|flag| !flag.starts_with("--edition")),
        );
        dylint_testing::ui::Test::src_base(env!("CARGO_CRATE_NAME"), "ui_trait_object_specified")
            .rustc_flags(flags)
            .dylint_toml(OBJECT_CLASSES)
            .run();
    }

    #[test]
    fn ui_trait_object_every()
    {
        dylint_testing::ui::Test::src_base(env!("CARGO_CRATE_NAME"), "ui_trait_object_every")
            .rustc_flags(trait_object_flags())
            .dylint_toml(EVERY_CLASS)
            .run();
    }

    #[test]
    fn ui_trait_object_refused()
    {
        dylint_testing::ui::Test::src_base(env!("CARGO_CRATE_NAME"), "ui_trait_object_refused")
            .rustc_flags(trait_object_flags())
            .dylint_toml(REFUSED_CLASSES)
            .run();
    }

    #[test]
    fn ui_trait_object_test_target()
    {
        let mut flags = trait_object_flags();
        flags.push("--test".to_owned());
        dylint_testing::ui::Test::src_base(env!("CARGO_CRATE_NAME"), "ui_trait_object_test_target")
            .rustc_flags(flags)
            .dylint_toml(OBJECT_CLASSES)
            .run();
    }

    /// The fixture crates of the allocation default: one by its whole name,
    /// one by the start of its name, and the test target.
    const ALLOCATION_DEFAULT: &str = r#"
[quenchant-dylints]
allocation_default_crates = ["refused", "accept*", "target"]
"#;

    /// A number, an empty entry and the bare `*` among the crates, a base
    /// directory that does not exist, and a count directory that is a number.
    const ALLOCATION_REFUSED: &str = r#"
[quenchant-dylints]
allocation_default_crates = [1, "", "*"]
allocation_base_records = "no-such-base-directory"
allocation_count_directory = 7
"#;

    /// A directory beside the test binary's target directory, emptied.
    ///
    /// # Specification
    /// - ensures: the path `name` in the Cargo target directory that holds the
    ///   running test binary, with no file in it.
    /// - panics: a test binary outside a Cargo target directory, or a stale
    ///   directory that cannot be removed, fails the test's setup.
    ///
    /// # Adequacy
    /// - hypothesis: L2 — each allocation test reads only what its own run
    ///   writes.
    /// - witness: `tests::ui_allocation_count`
    /// - witness: `tests::ui_allocation_base`
    #[spec(ensures: |output| output.ends_with(name) && !output.exists())]
    fn emptied(name: &std::path::Path) -> std::path::PathBuf
    {
        let directory = std::env::current_exe()
            .expect("the running test binary has a path on disk")
            .parent()
            .and_then(std::path::Path::parent)
            .and_then(std::path::Path::parent)
            .expect("the test binary lives in a Cargo target directory")
            .join(name);
        if directory.exists() {
            std::fs::remove_dir_all(&directory).expect("a stale directory can be removed");
        }
        directory
    }

    /// The one file of `directory` whose name holds `marker`.
    ///
    /// # Specification
    /// - ensures: the path of the single entry of `directory` whose name holds
    ///   `marker`.
    /// - panics: a directory that cannot be read, or no entry or more than one
    ///   that matches, fails the test.
    ///
    /// # Adequacy
    /// - hypothesis: L2 — each allocation test finds the file its fixture's
    ///   unit writes.
    /// - witness: `tests::ui_allocation_count`
    /// - witness: `tests::ui_allocation_base`
    #[spec(ensures: |output| output.starts_with(directory))]
    fn written_for(
        directory: &std::path::Path,
        marker: &std::ffi::OsStr,
    ) -> std::path::PathBuf
    {
        let marker = marker.to_string_lossy();
        let mut matching: Vec<std::path::PathBuf> = std::fs::read_dir(directory)
            .expect("the pass wrote its directory")
            .map(|entry| entry.expect("an entry is readable").path())
            .filter(|path| path.to_string_lossy().contains(&*marker))
            .collect();
        assert_eq!(
            matching.len(),
            1,
            "one file of {} names {marker}: {matching:?}",
            directory.display()
        );
        matching.pop().expect("one file names the marker")
    }

    #[test]
    fn ui_allocation_default()
    {
        dylint_testing::ui::Test::src_base(env!("CARGO_CRATE_NAME"), "ui_allocation_default")
            .rustc_flags(trait_object_flags())
            .dylint_toml(ALLOCATION_DEFAULT)
            .run();
    }

    #[test]
    fn ui_allocation_default_refused()
    {
        dylint_testing::ui::Test::src_base(
            env!("CARGO_CRATE_NAME"),
            "ui_allocation_default_refused",
        )
        .rustc_flags(trait_object_flags())
        .dylint_toml(ALLOCATION_REFUSED)
        .run();
    }

    #[test]
    fn ui_allocation_default_specified()
    {
        let mut flags = fixture_extern_flags();
        flags.extend(
            [
                "-Dunknown-lints",
                "-Aprimitive_signature",
                "-Asingle_field_struct_needs_transparent_repr",
                "-Aerased_error_signature",
                "-Aspecification_present",
            ]
            .map(str::to_owned),
        );
        dylint_testing::ui::Test::src_base(
            env!("CARGO_CRATE_NAME"),
            "ui_allocation_default_specified",
        )
        .rustc_flags(flags)
        .dylint_toml(ALLOCATION_DEFAULT)
        .run();
    }

    /// The followed fixture crate, by its whole name; the other crate of the
    /// directory is not named.
    const REPEATED_CALL: &str = r#"
[quenchant-dylints]
repeated_call_crates = ["called"]
"#;

    /// A number, an empty entry and the bare `*` among the followed crates.
    const REPEATED_CALL_REFUSED: &str = r#"
[quenchant-dylints]
repeated_call_crates = [1, "", "*"]
"#;

    /// The flags of the call fixtures: the trait-object flags and the two loop
    /// rules denied.
    ///
    /// # Specification
    /// - ensures: [`trait_object_flags`], `-Dallocation_in_repeated_body` and
    ///   `-Dclone_in_loop`.
    /// - panics: none.
    ///
    /// # Adequacy
    /// - hypothesis: L2 — the fixtures see the loop rules' findings at the
    ///   level the cost fixtures give them.
    /// - witness: `tests::ui_repeated_call`
    /// - witness: `tests::ui_repeated_call_refused`
    #[spec(ensures: |output| output.iter().any(|flag| flag == "-Dallocation_in_repeated_body"))]
    fn repeated_call_flags() -> Vec<String>
    {
        let mut flags = trait_object_flags();
        flags.extend(["-Dallocation_in_repeated_body", "-Dclone_in_loop"].map(str::to_owned));
        flags
    }

    #[test]
    fn ui_repeated_call()
    {
        dylint_testing::ui::Test::src_base(env!("CARGO_CRATE_NAME"), "ui_repeated_call")
            .rustc_flags(repeated_call_flags())
            .dylint_toml(REPEATED_CALL)
            .run();
    }

    #[test]
    fn ui_repeated_call_refused()
    {
        dylint_testing::ui::Test::src_base(env!("CARGO_CRATE_NAME"), "ui_repeated_call_refused")
            .rustc_flags(repeated_call_flags())
            .dylint_toml(REPEATED_CALL_REFUSED)
            .run();
    }

    #[test]
    fn ui_allocation_default_test_target()
    {
        let mut flags = trait_object_flags();
        flags.push("--test".to_owned());
        dylint_testing::ui::Test::src_base(
            env!("CARGO_CRATE_NAME"),
            "ui_allocation_default_test_target",
        )
        .rustc_flags(flags)
        .dylint_toml(ALLOCATION_DEFAULT)
        .run();
    }

    /// The fixture crate of the container rule by its whole name, and the test
    /// target. The crate `untaken` is not listed.
    const STD_CONTAINER_CRATES: &str = r#"
[quenchant-dylints]
std_container_crates = ["derived", "expectations", "refused", "target"]
"#;

    /// A number, an empty entry and the bare `*` among the crates.
    const STD_CONTAINER_REFUSED: &str = r#"
[quenchant-dylints]
std_container_crates = [1, "", "*"]
"#;

    #[test]
    fn ui_std_container()
    {
        dylint_testing::ui::Test::src_base(env!("CARGO_CRATE_NAME"), "ui_std_container")
            .rustc_flags(trait_object_flags())
            .dylint_toml(STD_CONTAINER_CRATES)
            .run();
    }

    #[test]
    fn ui_std_container_expectations()
    {
        dylint_testing::ui::Test::src_base(
            env!("CARGO_CRATE_NAME"),
            "ui_std_container_expectations",
        )
        .rustc_flags(trait_object_flags())
        .dylint_toml(STD_CONTAINER_CRATES)
        .run();
    }

    #[test]
    fn ui_std_container_derived()
    {
        let mut flags = fixture_extern_flags();
        flags.extend(
            trait_object_flags()
                .into_iter()
                .filter(|flag| !flag.starts_with("--edition")),
        );
        dylint_testing::ui::Test::src_base(env!("CARGO_CRATE_NAME"), "ui_std_container_derived")
            .rustc_flags(flags)
            .dylint_toml(STD_CONTAINER_CRATES)
            .run();
    }

    #[test]
    fn ui_std_container_refused()
    {
        dylint_testing::ui::Test::src_base(env!("CARGO_CRATE_NAME"), "ui_std_container_refused")
            .rustc_flags(trait_object_flags())
            .dylint_toml(STD_CONTAINER_REFUSED)
            .run();
    }

    #[test]
    fn ui_std_container_test_target()
    {
        let mut flags = trait_object_flags();
        flags.push("--test".to_owned());
        dylint_testing::ui::Test::src_base(
            env!("CARGO_CRATE_NAME"),
            "ui_std_container_test_target",
        )
        .rustc_flags(flags)
        .dylint_toml(STD_CONTAINER_CRATES)
        .run();
    }

    /// The count holds every function of a unit outside the default, refuses
    /// none, and writes the unit's report.
    #[test]
    fn ui_allocation_count()
    {
        let counts = emptied(std::path::Path::new("ui-allocation-counts"));
        dylint_testing::ui::Test::src_base(env!("CARGO_CRATE_NAME"), "ui_allocation_count")
            .rustc_flags(trait_object_flags())
            .dylint_toml(format!(
                "[quenchant-dylints]\nallocation_count_directory = \"{}\"\n",
                counts.display()
            ))
            .run();
        let report = written_for(
            &counts,
            std::ffi::OsStr::new("ui_allocation_count_counted_rs."),
        );
        let text = std::fs::read_to_string(&report).expect("the report is readable");
        let line: serde_json::Value =
            serde_json::from_str(&text).expect("the report is one JSON line");
        assert_eq!(
            line.get("crate").and_then(serde_json::Value::as_str),
            Some("counted")
        );
        for (key, expected) in [
            ("held", 6_u64),
            ("refused", 4),
            ("declared", 1),
            ("allocator", 2),
            ("signature", 1),
            ("dynamic", 1),
        ] {
            assert_eq!(
                line.get(key).and_then(serde_json::Value::as_u64),
                Some(expected),
                "the report's {key}: {text}"
            );
        }
    }

    /// Outside the default, the base's records hold a function whose body
    /// changes and one the base lacks, and leave one whose body is the same.
    ///
    /// The first run writes the evidence records of a copy of the fixture.
    /// The test removes one function's record from them and changes
    /// another's body hash, and the second run reads them as its base. The
    /// two runs take different `-C metadata`, as a base and a head do when a
    /// dependency moves, so the kept function also shows that the hash
    /// holds no crate's identity. They also take different manifest
    /// directories, as a base built in a scratch worktree does, and the
    /// function that reads its directory is kept. The head alone declares
    /// `clap_builder` before any path names `clap`, so the crate that defines
    /// `Command` loads before the crate that re-exports it, as a crate's first
    /// `use` of a dependency does. The function that holds a `Command` is
    /// kept. The head adds a field before the field that a function reads,
    /// and that function is kept.
    #[test]
    fn ui_allocation_base()
    {
        use core::fmt::Write as _;

        let flags = |metadata: &str| {
            let mut flags = fixture_extern_flags();
            flags.extend(
                trait_object_flags()
                    .into_iter()
                    .filter(|flag| !flag.starts_with("--edition")),
            );
            flags.push(format!("-Cmetadata={metadata}"));
            flags
        };

        let records = emptied(std::path::Path::new("ui-allocation-base-records"));
        let base = emptied(std::path::Path::new("ui-allocation-base"));
        dylint_testing::ui::Test::src_base(env!("CARGO_CRATE_NAME"), "ui_allocation_base_record")
            .rustc_flags(flags("base"))
            .dylint_toml(format!(
                "[quenchant-dylints]\nevidence_directory = \"{}\"\n",
                records.display()
            ))
            .run();
        let record = written_for(
            &records,
            std::ffi::OsStr::new("ui_allocation_base_record_held_rs."),
        );
        let name = record
            .file_name()
            .expect("a record has a file name")
            .to_string_lossy()
            .replace(
                "ui_allocation_base_record_held_rs",
                "ui_allocation_base_held_rs",
            );
        let text = std::fs::read_to_string(&record).expect("the record is readable");
        let mut hashed = 0_usize;
        let mut lines = String::new();
        for line in text.lines() {
            let mut value: serde_json::Value =
                serde_json::from_str(line).expect("each record line is JSON");
            let path = value.get("path").and_then(serde_json::Value::as_str);
            if value.get("body").is_some() {
                hashed = hashed.saturating_add(1);
            }
            if path == Some("held::fresh") {
                continue;
            }
            if path == Some("held::changed")
                && let Some(fields) = value.as_object_mut()
            {
                let scheme = fields
                    .get("body")
                    .and_then(serde_json::Value::as_str)
                    .and_then(|body| body.split_once('-'))
                    .map(|(scheme, _)| scheme.to_owned())
                    .expect("a body hash carries its scheme");
                fields.insert(
                    "body".to_owned(),
                    serde_json::Value::String(format!("{scheme}-{}", "0".repeat(32))),
                );
            }
            writeln!(lines, "{value}").expect("a string takes each record");
        }
        assert_eq!(
            hashed, 7,
            "each function of the fixture has a body hash: {text}"
        );
        std::fs::create_dir_all(&base).expect("the base directory can be made");
        std::fs::write(base.join(name), lines).expect("the base record can be written");
        dylint_testing::ui::Test::src_base(env!("CARGO_CRATE_NAME"), "ui_allocation_base")
            .rustc_flags(flags("head"))
            .dylint_toml(format!(
                "[quenchant-dylints]\nallocation_base_records = \"{}\"\n",
                base.display()
            ))
            .run();
    }

    /// Outside the default, a unit whose base holds no record of it, or a
    /// record whose hashes carry another scheme, takes no base and holds
    /// nothing: its package is untouched, or another compiler or an earlier
    /// library wrote the record.
    #[test]
    fn ui_allocation_base_unread()
    {
        let base = emptied(std::path::Path::new("ui-allocation-base-unread"));
        std::fs::create_dir_all(&base).expect("the base directory can be made");
        let configuration = format!(
            "[quenchant-dylints]\nallocation_base_records = \"{}\"\n",
            base.display()
        );
        dylint_testing::ui::Test::src_base(env!("CARGO_CRATE_NAME"), "ui_allocation_base_unread")
            .rustc_flags(trait_object_flags())
            .dylint_toml(configuration.clone())
            .run();
        let other = ["kept", "changed", "fresh", "main"]
            .map(|name| {
                format!(
                    r#"{{"record":"item","path":"held::{name}","kind":"fn","body":"ffffffff-{}"}}"#,
                    "0".repeat(32)
                )
            })
            .join("\n");
        std::fs::write(
            base.join("ui_allocation_base_unread_held_rs.bin.jsonl"),
            other,
        )
        .expect("the base record can be written");
        dylint_testing::ui::Test::src_base(env!("CARGO_CRATE_NAME"), "ui_allocation_base_unread")
            .rustc_flags(trait_object_flags())
            .dylint_toml(configuration)
            .run();
    }

    /// Outside the default, an empty base record is a unit new at the base,
    /// and each of its functions is held.
    #[test]
    fn ui_allocation_base_new()
    {
        let base = emptied(std::path::Path::new("ui-allocation-base-new"));
        std::fs::create_dir_all(&base).expect("the base directory can be made");
        std::fs::write(base.join("ui_allocation_base_new_held_rs.bin.jsonl"), "")
            .expect("the base record can be written");
        dylint_testing::ui::Test::src_base(env!("CARGO_CRATE_NAME"), "ui_allocation_base_new")
            .rustc_flags(trait_object_flags())
            .dylint_toml(format!(
                "[quenchant-dylints]\nallocation_base_records = \"{}\"\n",
                base.display()
            ))
            .run();
    }

    /// Cargo's selected build, rather than cache order, identifies UI
    /// dependencies.
    ///
    /// Ordinary and instrumented facade artifacts can share a compiler and a
    /// target directory. The UI matrix needs the instrumented unit
    /// specifically; a compiler stamp alone cannot identify that feature
    /// interpretation.
    ///
    /// # Specification
    /// - ensures: builds the fixture packages and real C++ bridge macro with
    ///   the facade's `anodized` feature enabled, returning their exact
    ///   artifact paths and dependency directories from an isolated Cargo
    ///   target.
    /// - ensures: the fixture edition and instrumentation cfg match that
    ///   interpretation.
    /// - ensures: the whole dependency graph receives the compiler-policy cfg,
    ///   preserving inherited flags with Cargo's encoded-flags precedence.
    /// - panics: a failed build, invalid Cargo output, or missing selected
    ///   artifact fails setup instead of selecting a different cached
    ///   configuration.
    ///
    /// # Adequacy
    /// - hypothesis: L3 the UI matrix exercises real specification expansion
    ///   even when ordinary and instrumented artifacts coexist in the workspace
    ///   cache; arithmetic and absence controls compile against the selected
    ///   public library artifacts rather than nominal lookalikes.
    /// - witness: `tests::ui_specifications`
    /// - witness: `tests::ui_arithmetic`
    /// - witness: `tests::ui_options`
    /// - witness: `tests::ui_safety`
    #[spec(ensures: |output| output.first().is_some_and(|flag| flag == "--edition=2024")
        && output.windows(2_usize).any(|pair| matches!(pair, [flag, value] if flag == "--cfg" && value == "anodized_panic")))]
    fn fixture_extern_flags() -> Vec<String>
    {
        let test_binary =
            std::env::current_exe().expect("the running test binary has a path on disk");
        // Cache pruning treats entries inside a profile's deps directory as
        // compiler artifacts. A complete nested Cargo tree belongs beside
        // that profile, where its own fingerprints and dependencies survive.
        let target = test_binary
            .parent()
            .expect("the test binary lives in Cargo's deps directory")
            .parent()
            .expect("the deps directory lives in a Cargo profile directory")
            .parent()
            .expect("the profile directory lives in a Cargo target directory")
            .join("ui-specification-deps");
        let inherited = std::env::var_os("CARGO_ENCODED_RUSTFLAGS").map_or_else(
            || {
                std::env::var("RUSTFLAGS")
                    .unwrap_or_default()
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join("\u{1f}")
            },
            |flags| flags.into_string().expect("Cargo flags are Unicode"),
        );
        let policy_flags = if inherited.is_empty() {
            "--cfg=quenchant_compiler_policy\u{1f}--cfg=anodized_panic".to_owned()
        }
        else {
            format!("{inherited}\u{1f}--cfg=quenchant_compiler_policy\u{1f}--cfg=anodized_panic")
        };
        let output = std::process::Command::new(env!("CARGO"))
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .env("CARGO_ENCODED_RUSTFLAGS", policy_flags)
            .args([
                "test",
                "--no-run",
                "--locked",
                "--message-format=json",
                "-p",
                "quenchant-anodized",
                "-p",
                "quenchant-fixture-macros",
                "-p",
                "quenchant-arith",
                "-p",
                "quenchant-shape",
                "--features",
                "quenchant-anodized/anodized",
                "--target-dir",
            ])
            .arg(&target)
            .output()
            .expect("Cargo can build the UI fixture dependencies");
        assert!(
            output.status.success(),
            "UI dependency build failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let mut anodized = None;
        let mut upstream_anodized = None;
        let mut fixture_macros = None;
        let mut arithmetic = None;
        let mut shape = None;
        let mut directories = alloc::collections::BTreeSet::new();
        let mut cxx = None;
        let mut serde = None;
        let mut clap = None;
        let mut clap_builder = None;
        let mut rayon = None;
        for message in
            serde_json::Deserializer::from_slice(&output.stdout).into_iter::<serde_json::Value>()
        {
            let message = message.expect("Cargo emits valid JSON messages");
            if message.get("reason").and_then(serde_json::Value::as_str)
                != Some("compiler-artifact")
            {
                continue;
            }
            let target = message
                .get("target")
                .and_then(|target| target.get("name"))
                .and_then(serde_json::Value::as_str);
            let instrumented = target == Some("anodized")
                && message
                    .get("features")
                    .and_then(serde_json::Value::as_array)
                    .is_some_and(|features| features.iter().any(|feature| feature == "anodized"));
            let filenames = message
                .get("filenames")
                .and_then(serde_json::Value::as_array)
                .expect("compiler artifacts report their filenames");
            for filename in filenames {
                let path =
                    std::path::Path::new(filename.as_str().expect("an artifact filename is text"));
                let extension = path.extension().and_then(std::ffi::OsStr::to_str);
                if !matches!(extension, Some("rlib" | "rmeta"))
                    && extension != Some(std::env::consts::DLL_EXTENSION)
                {
                    continue;
                }
                let parent = path.parent().expect("Cargo artifact paths have a parent");
                if !directories.contains(parent) {
                    directories.insert(parent.to_path_buf());
                }
                // A library's rlib holds only a stub of its metadata; the
                // fixtures emit metadata alone, so each takes the full
                // `.rmeta`.
                match (target, extension) {
                    (Some("anodized_macros"), Some(extension))
                        if extension == std::env::consts::DLL_EXTENSION =>
                    {
                        upstream_anodized = Some(path.to_path_buf());
                    },
                    (Some("cxx"), Some("rmeta")) => {
                        cxx = Some(path.to_path_buf());
                    },
                    (Some("serde"), Some("rmeta")) => {
                        serde = Some(path.to_path_buf());
                    },
                    (Some("clap"), Some("rmeta")) => {
                        clap = Some(path.to_path_buf());
                    },
                    (Some("clap_builder"), Some("rmeta")) => {
                        clap_builder = Some(path.to_path_buf());
                    },
                    (Some("rayon"), Some("rmeta")) => {
                        rayon = Some(path.to_path_buf());
                    },
                    (Some("anodized"), Some("rmeta")) if instrumented => {
                        anodized = Some(path.to_path_buf());
                    },
                    (Some("quenchant_arith"), Some("rmeta")) => {
                        arithmetic = Some(path.to_path_buf());
                    },
                    (Some("quenchant_shape"), Some("rmeta")) => {
                        shape = Some(path.to_path_buf());
                    },
                    (Some("quenchant_fixture_macros"), Some(extension))
                        if extension == std::env::consts::DLL_EXTENSION =>
                    {
                        fixture_macros = Some(path.to_path_buf());
                    },
                    _ => {},
                }
            }
        }
        let anodized = anodized.expect("Cargo reported the instrumented facade rlib");
        let upstream_anodized =
            upstream_anodized.expect("Cargo reported the upstream anodized macro library");
        let fixture_macros = fixture_macros.expect("Cargo reported the fixture macro library");
        let arithmetic = arithmetic.expect("Cargo reported the arithmetic library");
        let shape = shape.expect("Cargo reported the reason-bearing shape library");
        let cxx = cxx.expect("Cargo reported the real C++ bridge library");
        let serde = serde.expect("Cargo reported the serde library");
        let clap = clap.expect("Cargo reported the clap library");
        let clap_builder = clap_builder.expect("Cargo reported the clap builder library");
        let rayon = rayon.expect("Cargo reported the rayon library");
        let mut flags = vec!["--edition=2024".to_owned()];
        for directory in directories {
            flags.push("-L".to_owned());
            flags.push(format!("dependency={}", directory.display()));
        }
        flags.extend([
            "--extern".to_owned(),
            format!("anodized={}", anodized.display()),
            "--extern".to_owned(),
            format!("anodized_backend={}", upstream_anodized.display()),
            "--extern".to_owned(),
            format!("quenchant_fixture_macros={}", fixture_macros.display()),
            "--extern".to_owned(),
            format!("quenchant_arith={}", arithmetic.display()),
            "--extern".to_owned(),
            format!("quenchant_shape={}", shape.display()),
            "--extern".to_owned(),
            format!("cxx={}", cxx.display()),
            "--extern".to_owned(),
            format!("serde={}", serde.display()),
            "--extern".to_owned(),
            format!("clap={}", clap.display()),
            "--extern".to_owned(),
            format!("clap_builder={}", clap_builder.display()),
            "--extern".to_owned(),
            format!("rayon={}", rayon.display()),
            "--cfg".to_owned(),
            "anodized_panic".to_owned(),
        ]);
        flags
    }
}
