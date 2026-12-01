//! Primitive exposure before a declared local transparent boundary.
//!
//! HIR preserves how a signature was written; normalized compiler types expose
//! aliases and substitutions. Walking them together prevents either spelling
//! from hiding a primitive inside references, pointers, aggregates, function
//! signatures, or inspected generic arguments.
//!
//! The first local transparent ADT stops this traversal. That is a structural
//! policy boundary, not evidence that its name or domain meaning is adequate.
//! Async outputs also need their declared HIR view when normalization exposes
//! only an opaque future. An explicit worklist bounds traversal by the visited
//! type structure instead of the host stack's recursion depth.

use anodized::spec;
use quenchant_shape::shape::Maybe;

quenchant_shape::reason_enum! {
    /// Only the first trait bound participates in this opaque-future projection.
    mod future_bound {
        /// Why no recognized future reference is available.
        #[derive(Clone, Copy, Debug, Eq, PartialEq)]
        pub enum Missing {
            /// The opaque type has no trait bound.
            NoTraitBound,
            /// Its first trait bound is not the language's Future trait.
            FirstTraitNotFuture,
        }
    }
}

quenchant_shape::reason_enum! {
    /// Output inspection accepts exactly one associated-type equality.
    mod future_output {
        /// Why the trait reference supplies no inspectable output type.
        #[derive(Clone, Copy, Debug, Eq, PartialEq)]
        pub enum Missing {
            /// No final path segment exists.
            NoSegment,
            /// The final segment carries no generic arguments.
            NoArguments,
            /// The argument list does not contain exactly one constraint.
            ConstraintCount,
            /// The sole constraint names something other than Output.
            NotOutput,
            /// The Output constraint does not supply a type.
            NotType,
        }
    }
}

quenchant_shape::reason_enum! {
    /// Generic traversal needs the syntax on the final path segment.
    mod path_arguments {
        /// Why this path has no argument list.
        #[derive(Clone, Copy, Debug, Eq, PartialEq)]
        pub enum Missing {
            /// A resolved path has no final segment.
            NoSegment,
            /// Its final segment carries no arguments.
            NoArguments,
        }
    }
}

use core::ops::ControlFlow;
use std::collections::HashSet;

use clippy_utils::diagnostics::span_lint;
use clippy_utils::visitors::for_each_expr_without_closures;
use rustc_hir::Expr;
use rustc_hir::ExprKind;
use rustc_hir::FnDecl;
use rustc_hir::FnRetTy;
use rustc_hir::GenericArg;
use rustc_hir::GenericArgs;
use rustc_hir::GenericBound;
use rustc_hir::OpaqueTy;
use rustc_hir::PrimTy;
use rustc_hir::QPath;
use rustc_hir::TraitRef;
use rustc_hir::Ty;
use rustc_hir::TyKind;
use rustc_hir::def::DefKind;
use rustc_hir::def::Res;
use rustc_hir::def_id::LocalDefId;
use rustc_lint::LateContext;
use rustc_middle::ty as rustc_ty;
use rustc_span::Span;
use rustc_span::symbol::sym;

use crate::PRIMITIVE_SIGNATURE;
use crate::semantic::ContainsPrimitive;
use crate::semantic::DiagnosticCount;
use crate::semantic::DisallowedPrimitive;
use crate::semantic::PrimitiveDiagnosticEmitted;
use crate::semantic::SemanticBoundaryAdt;

/// Explicit continuation state preserves signature traversal and diagnostic
/// order.
enum PrimitiveWork<'tcx>
{
    /// Source spelling remains paired with its instantiated type.
    SemanticTy(&'tcx Ty<'tcx>, rustc_ty::Ty<'tcx>),
    /// Declared parameters remain paired with the instantiated function
    /// signature.
    SemanticFnDecl(&'tcx FnDecl<'tcx>, rustc_ty::FnSig<'tcx>),
    /// Source-only inspection preserves a declared type hidden by
    /// normalization.
    HirTy(&'tcx Ty<'tcx>),
    /// Function-pointer syntax is traversed without a substituted signature.
    HirFnDecl(&'tcx FnDecl<'tcx>),
    /// An opaque future still exposes a declared output for inspection.
    Opaque(&'tcx OpaqueTy<'tcx>),
    /// Source-level output inspection follows generic arguments across opaque
    /// normalization.
    ///
    /// An async return's normalized future hides the declared output. This path
    /// therefore applies the boundary rule directly to HIR: only a local
    /// transparent type stops descent. A nominal container such as `Option<u8>`
    /// cannot hide its primitive argument.
    OpaqueOutputTy(&'tcx Ty<'tcx>),
    /// A path-level diagnostic remains available if no descendant supplied one.
    PathFallback(&'tcx Ty<'tcx>, DiagnosticCount),
}

/// Signature inspection follows inputs and explicit outputs until a declared
/// semantic boundary.
///
/// # Specification
/// - requires: `fn_decl` and `fn_sig` describe the same function, `fn_sig`
///   instantiated with identity arguments.
/// - ensures: one diagnostic is emitted per offending HIR span, in declaration
///   order; a type whose substituted form reaches no disallowed primitive
///   before a local transparent ADT emits nothing.
/// - provides: the answer to whether the declaration exposes a primitive.
/// - panics: none.
/// - executable: none — rustc emits diagnostics without a queryable per-call
///   diagnostic result.
///
/// # Termination
/// - reason: no recursion; the traversal is a loop over an explicit worklist.
/// - measure: the total size of the HIR and middle type trees still on the
///   worklist.
/// - boundedness: every push replaces one item with strict subterms of it, and
///   type trees are finite.
/// - input recursion: none.
///
/// # Adequacy
/// - hypothesis: L3 — the UI matrix separates direct primitives, primitives
///   under each structural layer, primitives behind aliases and generic
///   containers, and nominal transparent leaves that must pass.
/// - witness: `tests::ui`
pub fn check_fn_decl<'tcx>(
    cx: &LateContext<'tcx>,
    fn_decl: &'tcx FnDecl<'tcx>,
    fn_sig: rustc_ty::FnSig<'tcx>,
) -> PrimitiveDiagnosticEmitted
{
    let mut work = vec![PrimitiveWork::SemanticFnDecl(fn_decl, fn_sig)];
    let mut diagnostics = DiagnosticCount(0_usize);
    while let Some(item) = work.pop() {
        match item {
            PrimitiveWork::SemanticTy(ty, semantic_ty) => {
                let semantic_ty = normalize_middle_ty(cx, semantic_ty);
                if !middle_ty_contains_primitive(cx, semantic_ty).0 {
                    work.push(PrimitiveWork::HirTy(ty));
                    continue;
                }
                #[expect(
                    clippy::wildcard_enum_match_arm,
                    reason = "`TyKind` is rustc's type kind, whose variants move with the pinned \
                              nightly; only a matching slice, array or tuple descends"
                )]
                match ty.kind {
                    TyKind::Slice(inner) | TyKind::Array(inner, _) => match *semantic_ty.kind() {
                        rustc_ty::Slice(semantic_inner) | rustc_ty::Array(semantic_inner, _) => {
                            work.push(PrimitiveWork::SemanticTy(inner, semantic_inner));
                        },
                        _ => {
                            emit_primitive(cx, ty.span);
                            diagnostics.0 = diagnostics.0.saturating_add(1_usize);
                        },
                    },
                    TyKind::Ptr(pointee, _) => {
                        if let rustc_ty::RawPtr(semantic_inner, _) = *semantic_ty.kind() {
                            work.push(PrimitiveWork::SemanticTy(pointee, semantic_inner));
                        }
                        else {
                            emit_primitive(cx, ty.span);
                            diagnostics.0 = diagnostics.0.saturating_add(1_usize);
                        }
                    },
                    TyKind::Ref(_, pointee, _) => {
                        if let rustc_ty::Ref(_, semantic_inner, _) = *semantic_ty.kind() {
                            work.push(PrimitiveWork::SemanticTy(pointee, semantic_inner));
                        }
                        else {
                            emit_primitive(cx, ty.span);
                            diagnostics.0 = diagnostics.0.saturating_add(1_usize);
                        }
                    },
                    TyKind::FnPtr(fn_ptr) => {
                        if let rustc_ty::FnPtr(sig_tys, header) = *semantic_ty.kind() {
                            work.push(PrimitiveWork::SemanticFnDecl(
                                fn_ptr.decl,
                                sig_tys.with(header).skip_binder(),
                            ));
                        }
                        else {
                            emit_primitive(cx, ty.span);
                            diagnostics.0 = diagnostics.0.saturating_add(1_usize);
                        }
                    },
                    TyKind::Tup(types) => match *semantic_ty.kind() {
                        rustc_ty::Tuple(semantic_types) if semantic_types.len() == types.len() => {
                            for (inner, semantic_inner) in
                                types.iter().zip(semantic_types.iter()).rev()
                            {
                                work.push(PrimitiveWork::SemanticTy(inner, semantic_inner));
                            }
                        },
                        _ => {
                            emit_primitive(cx, ty.span);
                            diagnostics.0 = diagnostics.0.saturating_add(1_usize);
                        },
                    },
                    TyKind::Path(ref qpath) => {
                        work.push(PrimitiveWork::PathFallback(ty, diagnostics));
                        // economy: positional pairing can misidentify a
                        // descendant span when
                        // aliases reorder or discard arguments, as `type
                        // Flip<A, B> = Result<B, A>`
                        // does. `PathFallback` preserves the denial when
                        // descendants supply none.
                        // Alias-aware substitution would improve span precision
                        // for alias-heavy inputs.
                        if let Maybe::Present(generic_args) = last_segment_args(qpath) {
                            let semantic_args = semantic_type_args(cx, semantic_ty);
                            // Pushed in argument order, then reversed in place,
                            // so the stack pops the first argument first.
                            let start = work.len();
                            work.extend(
                                generic_args
                                    .args
                                    .iter()
                                    .filter_map(|arg| match arg {
                                        &GenericArg::Type(generic_ty) => {
                                            Some(generic_ty.as_unambig_ty())
                                        },
                                        &GenericArg::Lifetime(_)
                                        | &GenericArg::Const(_)
                                        | &GenericArg::Infer(_) => None,
                                    })
                                    .zip(semantic_args)
                                    .map(|(hir_ty, semantic_arg)| {
                                        PrimitiveWork::SemanticTy(hir_ty, semantic_arg)
                                    }),
                            );
                            if let Some(pushed) = work.get_mut(start ..) {
                                pushed.reverse();
                            }
                        }
                    },
                    TyKind::Pat(inner, _) | TyKind::FieldOf(inner, _) | TyKind::View(inner, _) => {
                        work.push(PrimitiveWork::SemanticTy(inner, semantic_ty));
                    },
                    TyKind::OpaqueDef(opaque) => {
                        work.push(PrimitiveWork::Opaque(opaque));
                    },
                    TyKind::InferDelegation(_)
                    | TyKind::UnsafeBinder(_)
                    | TyKind::Never
                    | TyKind::TraitAscription(_)
                    | TyKind::TraitObject(..)
                    | TyKind::Err(_)
                    | TyKind::Infer(()) => {},
                }
            },
            PrimitiveWork::SemanticFnDecl(decl, sig) => {
                if let FnRetTy::Return(output) = decl.output {
                    work.push(PrimitiveWork::SemanticTy(output, sig.output()));
                }
                for (input, semantic_input) in decl.inputs.iter().zip(sig.inputs()).rev() {
                    work.push(PrimitiveWork::SemanticTy(input, *semantic_input));
                }
            },
            PrimitiveWork::HirTy(ty) => match ty.kind {
                TyKind::Slice(inner)
                | TyKind::Array(inner, _)
                | TyKind::Pat(inner, _)
                | TyKind::FieldOf(inner, _)
                | TyKind::View(inner, _) => {
                    work.push(PrimitiveWork::HirTy(inner));
                },
                TyKind::Ptr(pointee, _) | TyKind::Ref(_, pointee, _) => {
                    work.push(PrimitiveWork::HirTy(pointee));
                },
                TyKind::FnPtr(fn_ptr) => {
                    work.push(PrimitiveWork::HirFnDecl(fn_ptr.decl));
                },
                TyKind::Tup(types) => {
                    for inner in types.iter().rev() {
                        work.push(PrimitiveWork::HirTy(inner));
                    }
                },
                TyKind::Path(ref qpath) => {
                    if let Res::PrimTy(primitive) = cx.qpath_res(qpath, ty.hir_id)
                        && is_disallowed_primitive(primitive).0
                    {
                        emit_primitive(cx, ty.span);
                        diagnostics.0 = diagnostics.0.saturating_add(1_usize);
                    }
                },
                TyKind::OpaqueDef(opaque) => {
                    work.push(PrimitiveWork::Opaque(opaque));
                },
                TyKind::InferDelegation(_)
                | TyKind::UnsafeBinder(_)
                | TyKind::Never
                | TyKind::TraitAscription(_)
                | TyKind::TraitObject(..)
                | TyKind::Err(_)
                | TyKind::Infer(()) => {},
            },
            PrimitiveWork::HirFnDecl(decl) => {
                if let FnRetTy::Return(output) = decl.output {
                    work.push(PrimitiveWork::HirTy(output));
                }
                for input in decl.inputs.iter().rev() {
                    work.push(PrimitiveWork::HirTy(input));
                }
            },
            PrimitiveWork::Opaque(opaque) => {
                if let Maybe::Present(trait_ref) = future_trait_ref(cx, opaque)
                    && let Maybe::Present(output) = future_output_ty(trait_ref)
                {
                    work.push(PrimitiveWork::OpaqueOutputTy(output));
                }
            },
            PrimitiveWork::OpaqueOutputTy(ty) => match ty.kind {
                TyKind::Slice(inner)
                | TyKind::Array(inner, _)
                | TyKind::Pat(inner, _)
                | TyKind::FieldOf(inner, _)
                | TyKind::View(inner, _) => {
                    work.push(PrimitiveWork::OpaqueOutputTy(inner));
                },
                TyKind::Ptr(pointee, _) | TyKind::Ref(_, pointee, _) => {
                    work.push(PrimitiveWork::OpaqueOutputTy(pointee));
                },
                TyKind::FnPtr(fn_ptr) => {
                    work.push(PrimitiveWork::HirFnDecl(fn_ptr.decl));
                },
                TyKind::Tup(types) => {
                    for inner in types.iter().rev() {
                        work.push(PrimitiveWork::OpaqueOutputTy(inner));
                    }
                },
                TyKind::Path(ref qpath) => {
                    let resolution = cx.qpath_res(qpath, ty.hir_id);
                    if let Res::PrimTy(primitive) = resolution {
                        if is_disallowed_primitive(primitive).0 {
                            emit_primitive(cx, ty.span);
                            diagnostics.0 = diagnostics.0.saturating_add(1_usize);
                        }
                    }
                    else if !resolves_to_semantic_boundary(cx, resolution).0
                        && let Maybe::Present(generic_args) = last_segment_args(qpath)
                    {
                        for arg in generic_args.args.iter().rev() {
                            if let &GenericArg::Type(generic_ty) = arg {
                                work.push(PrimitiveWork::OpaqueOutputTy(
                                    generic_ty.as_unambig_ty(),
                                ));
                            }
                        }
                    }
                },
                TyKind::OpaqueDef(opaque) => {
                    work.push(PrimitiveWork::Opaque(opaque));
                },
                TyKind::InferDelegation(_)
                | TyKind::UnsafeBinder(_)
                | TyKind::Never
                | TyKind::TraitAscription(_)
                | TyKind::TraitObject(..)
                | TyKind::Err(_)
                | TyKind::Infer(()) => {},
            },
            PrimitiveWork::PathFallback(ty, snapshot) => {
                if diagnostics == snapshot {
                    emit_primitive(cx, ty.span);
                    diagnostics.0 = diagnostics.0.saturating_add(1_usize);
                }
            },
        }
    }
    PrimitiveDiagnosticEmitted(diagnostics.0 > 0_usize)
}

/// The first trait bound must identify the language future before output
/// inspection applies.
///
/// # Specification
/// - ensures: returns the first trait bound of the opaque type exactly when it
///   is the language's `Future`, and nothing otherwise.
/// - provides: `future_bound::Missing::NoTraitBound` means no trait occurs;
///   `FirstTraitNotFuture` means the first one has a different identity.
/// - panics: none.
///
/// # Adequacy
/// - hypothesis: L2 — compiler fixtures contrast accepted and refused forms
///   through their observable diagnostics.
/// - witness: `tests::ui`
#[spec(ensures: |output| match output {
    Maybe::Present(actual) => actual.trait_def_id() == cx.tcx.lang_items().future_trait()
        && opaque.bounds.iter().any(|bound| matches!(bound,
            GenericBound::Trait(poly) if core::ptr::eq(actual, &poly.trait_ref))),
    Maybe::Absent(_) => true,
})]
fn future_trait_ref<'tcx>(
    cx: &LateContext<'tcx>,
    opaque: &'tcx OpaqueTy<'tcx>,
) -> Maybe<&'tcx TraitRef<'tcx>, future_bound::Missing>
{
    let Some(trait_ref) = opaque.bounds.iter().find_map(|bound| match *bound {
        GenericBound::Trait(ref poly) => Some(&poly.trait_ref),
        GenericBound::Outlives(_) | GenericBound::Use(..) => None,
    })
    else {
        return Maybe::Absent(future_bound::Missing::NoTraitBound);
    };
    if trait_ref.trait_def_id() == cx.tcx.lang_items().future_trait() {
        return Maybe::Present(trait_ref);
    }
    Maybe::Absent(future_bound::Missing::FirstTraitNotFuture)
}

/// A single associated-type equality exposes the future's declared output.
///
/// # Specification
/// - ensures: returns the type bound to `Output` exactly when the reference's
///   last segment carries that one associated-type constraint.
/// - provides: `future_output::Missing` distinguishes absent path syntax
///   (`NoSegment`, `NoArguments`), a non-singleton `ConstraintCount`, a
///   differently named constraint (`NotOutput`), and a non-type one
///   (`NotType`).
/// - panics: none.
///
/// # Adequacy
/// - hypothesis: L2 — compiler fixtures contrast accepted and refused forms
///   through their observable diagnostics.
/// - witness: `tests::ui`
#[spec(ensures: |output| match output {
    Maybe::Present(actual) => trait_ref.path.segments.iter().filter_map(|segment| segment.args)
        .flat_map(|args| args.constraints).any(|constraint| constraint.ident.name == sym::Output
            && constraint.ty().is_some_and(|ty| core::ptr::eq(actual, ty))),
    Maybe::Absent(_) => true,
})]
fn future_output_ty<'tcx>(
    trait_ref: &'tcx TraitRef<'tcx>
) -> Maybe<&'tcx Ty<'tcx>, future_output::Missing>
{
    let Some(segment) = trait_ref.path.segments.last()
    else {
        return Maybe::Absent(future_output::Missing::NoSegment);
    };
    let Some(args) = segment.args
    else {
        return Maybe::Absent(future_output::Missing::NoArguments);
    };
    let [ref constraint] = *args.constraints
    else {
        return Maybe::Absent(future_output::Missing::ConstraintCount);
    };
    if constraint.ident.name != sym::Output {
        return Maybe::Absent(future_output::Missing::NotOutput);
    }
    constraint.ty().map_or(
        Maybe::Absent(future_output::Missing::NotType),
        Maybe::Present,
    )
}

/// Normalized ADT arguments and tuple components expose substituted child
/// types.
///
/// # Specification
/// - ensures: returns the type arguments of a normalized ADT and the components
///   of a tuple; every other type kind yields none.
/// - ensures: a nonempty result comes only from a normalized ADT or tuple.
/// - panics: none.
///
/// # Adequacy
/// - hypothesis: L2 — compiler fixtures contrast accepted and refused forms
///   through their observable diagnostics.
/// - witness: `tests::ui`
#[spec(ensures: |output| output.is_empty()
    || matches!(*normalize_middle_ty(cx, semantic_ty).kind(), rustc_ty::Adt(..) | rustc_ty::Tuple(_)))]
#[expect(
    clippy::wildcard_enum_match_arm,
    reason = "`TyKind` is rustc's type kind, whose variants move with the pinned nightly; only an \
              ADT or a tuple has type arguments"
)]
fn semantic_type_args<'tcx>(
    cx: &LateContext<'tcx>,
    semantic_ty: rustc_ty::Ty<'tcx>,
) -> Vec<rustc_ty::Ty<'tcx>>
{
    let semantic_ty = normalize_middle_ty(cx, semantic_ty);
    match *semantic_ty.kind() {
        rustc_ty::Adt(_, args) => args
            .iter()
            .filter_map(rustc_ty::GenericArg::as_type)
            .collect(),
        rustc_ty::Tuple(types) => types.iter().collect(),
        _ => Vec::new(),
    }
}

/// Final-segment syntax determines which generic arguments were written on a
/// path.
///
/// # Specification
/// - ensures: returns the arguments written on the path's last segment, for a
///   resolved and a type-relative path alike.
/// - provides: `path_arguments::Missing::NoSegment` means a resolved path is
///   empty; `NoArguments` means a final segment exists without arguments.
/// - panics: none.
///
/// # Adequacy
/// - hypothesis: L2 — compiler fixtures contrast accepted and refused forms
///   through their observable diagnostics.
/// - witness: `tests::ui`
#[spec(ensures: |output| match output {
    Maybe::Present(actual) => match *qpath {
        QPath::Resolved(_, path) => path.segments.iter().any(|segment|
            segment.args.is_some_and(|arguments| core::ptr::eq(actual, arguments))),
        QPath::TypeRelative(_, segment) => segment.args.is_some_and(|arguments| core::ptr::eq(actual, arguments)),
    },
    Maybe::Absent(_) => true,
})]
fn last_segment_args<'hir>(
    qpath: &QPath<'hir>
) -> Maybe<&'hir GenericArgs<'hir>, path_arguments::Missing>
{
    let segment = match *qpath {
        QPath::Resolved(_, path) => {
            let Some(segment) = path.segments.last()
            else {
                return Maybe::Absent(path_arguments::Missing::NoSegment);
            };
            segment
        },
        QPath::TypeRelative(_, segment) => segment,
    };
    segment.args.map_or(
        Maybe::Absent(path_arguments::Missing::NoArguments),
        Maybe::Present,
    )
}

/// The primitive policy fixes the scalar and string types that require a
/// nominal boundary.
///
/// # Specification
/// - ensures: answers affirmatively for `bool`, `char`, every integer and float
///   width, and `str`.
/// - provides: the banned set the whole traversal is keyed on.
/// - panics: none.
///
/// # Adequacy
/// - hypothesis: L2 — compiler fixtures contrast accepted and refused forms
///   through their observable diagnostics.
/// - witness: `tests::ui`
#[spec(ensures: |output| output.0 == matches!(primitive,
    PrimTy::Bool | PrimTy::Char | PrimTy::Int(_) | PrimTy::Uint(_) | PrimTy::Float(_) | PrimTy::Str))]
fn is_disallowed_primitive(primitive: PrimTy) -> DisallowedPrimitive
{
    DisallowedPrimitive(matches!(
        primitive,
        PrimTy::Bool
            | PrimTy::Char
            | PrimTy::Int(_)
            | PrimTy::Uint(_)
            | PrimTy::Float(_)
            | PrimTy::Str
    ))
}

/// A locally declared transparent ADT terminates primitive exposure analysis.
///
/// # Specification
/// - ensures: answers affirmatively exactly when the ADT is defined in this
///   crate and declares a transparent representation.
/// - provides: the boundary a signature traversal stops at.
/// - panics: none.
///
/// # Adequacy
/// - hypothesis: L2 — compiler fixtures contrast accepted and refused forms
///   through their observable diagnostics.
/// - witness: `tests::ui`
#[spec(ensures: |output| output.0 == (adt.did().is_local() && adt.repr().transparent()))]
fn is_semantic_boundary_adt(adt: rustc_ty::AdtDef<'_>) -> SemanticBoundaryAdt
{
    SemanticBoundaryAdt(adt.did().is_local() && adt.repr().transparent())
}

/// Source-path resolution applies the same local transparent boundary as
/// semantic types.
///
/// # Specification
/// - requires: `resolution` is the resolution of a type path.
/// - ensures: applies the same rule as [`is_semantic_boundary_adt`] without a
///   substituted type, so a syntactic walk cuts where a semantic one would.
/// - provides: the boundary rule for the async-output traversal, which has no
///   substituted type to walk beside it.
/// - panics: none.
///
/// # Adequacy
/// - hypothesis: L2 — compiler fixtures contrast accepted and refused forms
///   through their observable diagnostics.
/// - witness: `tests::ui`
#[spec(ensures: |output| {
    #[expect(clippy::wildcard_enum_match_arm, reason = "`Res` is rustc's path resolution, its variant set moving with the pinned nightly; only a local struct, enum or union definition is a boundary")]
    let boundary = match resolution {
        Res::Def(DefKind::Struct | DefKind::Enum | DefKind::Union, def_id) if def_id.is_local() => is_semantic_boundary_adt(cx.tcx.adt_def(def_id)).0,
        _ => false,
    };
    output.0 == boundary
})]
fn resolves_to_semantic_boundary(
    cx: &LateContext<'_>,
    resolution: Res,
) -> SemanticBoundaryAdt
{
    let Res::Def(DefKind::Struct | DefKind::Enum | DefKind::Union, def_id) = resolution
    else {
        return SemanticBoundaryAdt(false);
    };
    if !def_id.is_local() {
        return SemanticBoundaryAdt(false);
    }
    is_semantic_boundary_adt(cx.tcx.adt_def(def_id))
}

/// Primitive exposure is detected before traversal reaches an admitted nominal
/// boundary.
///
/// # Specification
/// - ensures: an admitted transparent root exposes no primitive.
/// - requires: `ty` is a substituted `rustc_middle` type in `cx`'s typing
///   environment.
/// - ensures: answers affirmatively exactly when some structural descendant of
///   `ty`, cut at the first local transparent ADT, is a banned primitive.
/// - provides: the pre-filter that keeps the HIR traversal off accepted types.
/// - panics: none.
///
/// # Termination
/// - reason: no recursion; the walk is a loop over an explicit worklist.
/// - measure: the total size of the middle type trees still pending.
/// - boundedness: each pop pushes only strict subterms, and middle types are
///   finite trees once aliases are normalized.
/// - input recursion: none.
///
/// # Adequacy
/// - hypothesis: L2 — compiler fixtures contrast accepted and refused forms
///   through their observable diagnostics.
/// - witness: `tests::ui`
#[spec(ensures: |output| !matches!(*normalize_middle_ty(cx, ty).kind(), rustc_ty::Adt(adt, _) if is_semantic_boundary_adt(adt).0) || !output.0)]
fn middle_ty_contains_primitive<'tcx>(
    cx: &LateContext<'tcx>,
    ty: rustc_ty::Ty<'tcx>,
) -> ContainsPrimitive
{
    let mut pending = vec![ty];
    while let Some(ty) = pending.pop() {
        let ty = normalize_middle_ty(cx, ty);
        #[expect(
            clippy::wildcard_enum_match_arm,
            reason = "`TyKind` is rustc's type kind, whose variants move with the pinned nightly; \
                      only the named kinds can hold a primitive"
        )]
        match *ty.kind() {
            rustc_ty::Bool
            | rustc_ty::Char
            | rustc_ty::Int(_)
            | rustc_ty::Uint(_)
            | rustc_ty::Float(_)
            | rustc_ty::Str => return ContainsPrimitive(true),
            rustc_ty::Array(inner, _)
            | rustc_ty::Pat(inner, _)
            | rustc_ty::Slice(inner)
            | rustc_ty::RawPtr(inner, _)
            | rustc_ty::Ref(_, inner, _) => pending.push(inner),
            rustc_ty::Tuple(types) => pending.extend(types.iter()),
            rustc_ty::FnPtr(sig_tys, header) => {
                let sig = sig_tys.with(header).skip_binder();
                pending.push(sig.output());
                pending.extend(sig.inputs().iter().rev());
            },
            rustc_ty::Adt(adt, _) if is_semantic_boundary_adt(adt).0 => {},
            rustc_ty::Adt(_, args) => {
                pending.extend(args.iter().filter_map(rustc_ty::GenericArg::as_type));
            },
            _ => {},
        }
    }
    ContainsPrimitive(false)
}

/// Typing-context normalization exposes aliases and projections where rustc can
/// resolve them.
///
/// Ownership analysis uses this same interpretation before classifying field
/// types. Sharing normalization prevents aliases from acquiring different
/// meanings in the signature and ownership analyses.
///
/// # Specification
/// - ensures: returns the normalized type where rustc can normalize it in this
///   context, and the type unchanged otherwise.
/// - panics: none.
///
/// # Adequacy
/// - hypothesis: L2 — compiler fixtures contrast accepted and refused forms
///   through their observable diagnostics.
/// - witness: `tests::ui`
#[spec(ensures: |output| output == cx.tcx.try_normalize_erasing_regions(cx.typing_env(), rustc_ty::Unnormalized::new_wip(ty)).unwrap_or(ty))]
pub fn normalize_middle_ty<'tcx>(
    cx: &LateContext<'tcx>,
    ty: rustc_ty::Ty<'tcx>,
) -> rustc_ty::Ty<'tcx>
{
    cx.tcx
        .try_normalize_erasing_regions(cx.typing_env(), rustc_ty::Unnormalized::new_wip(ty))
        .unwrap_or(ty)
}

/// The selected source span identifies the primitive exposure being reported.
///
/// # Specification
/// trivial.
fn emit_primitive(
    cx: &LateContext<'_>,
    span: Span,
)
{
    span_lint(
        cx,
        PRIMITIVE_SIGNATURE,
        span,
        "signature exposes a Rust primitive before a semantic wrapper boundary",
    );
}

/// The local functions whose signature a function pointer of another crate
/// fixes.
///
/// # Specification
/// trivial.
#[repr(transparent)]
#[derive(Debug, Default)]
pub struct ForeignPointers(HashSet<LocalDefId>);

impl ForeignPointers
{
    /// Each local function that a call of a function, a method or a
    /// constructor of another crate takes where its declaration states a
    /// function pointer: `SigHandler::Handler(on_signal)` fixes the signature
    /// of `on_signal`, as the trait fixes the signature of an implementation
    /// of a foreign trait. A parameter of a generic type, as the field of
    /// `Some`, fixes nothing.
    ///
    /// # Specification
    /// - ensures: holds a local function exactly when some body of the crate
    ///   passes its path as an argument of a call whose callee is defined in
    ///   another crate, and the callee's declaration states a function pointer
    ///   at that argument.
    /// - panics: none.
    /// - executable: none — a predicate could only walk each body again.
    ///
    /// # Cost
    /// - allocation: one entry for each such function, setup
    ///
    /// # Adequacy
    /// - hypothesis: L3 — two functions that a foreign intrinsic takes as
    ///   pointers are accepted; a function called directly and one that `Some`
    ///   takes as a pointer are refused.
    /// - witness: `tests::ui`
    #[expect(
        clippy::wildcard_enum_match_arm,
        reason = "`ExprKind` is rustc's, its variants moving with the pinned nightly; only a call \
                  and a method call hand a function to a declaration"
    )]
    pub fn collect(cx: &LateContext<'_>) -> Self
    {
        let mut fixed = HashSet::new();
        for owner in cx.tcx.hir_body_owners() {
            let body = cx.tcx.hir_body_owned_by(owner);
            let results = cx.tcx.typeck(owner);
            let _done: Option<()> =
                for_each_expr_without_closures(body.value, |expr: &Expr<'_>| {
                    let (callee, receivers, arguments) = match expr.kind {
                        ExprKind::Call(callee, arguments) => match callee.kind {
                            ExprKind::Path(ref path) => (
                                results.qpath_res(path, callee.hir_id).opt_def_id(),
                                0_usize,
                                arguments,
                            ),
                            _ => (None, 0_usize, arguments),
                        },
                        ExprKind::MethodCall(_, _, arguments, _) => (
                            results.type_dependent_def_id(expr.hir_id),
                            1_usize,
                            arguments,
                        ),
                        _ => (None, 0_usize, &[][..]),
                    };
                    let Some(callee) = callee.filter(|&callee| {
                        !callee.is_local()
                            && matches!(
                                cx.tcx.def_kind(callee),
                                DefKind::Fn | DefKind::AssocFn | DefKind::Ctor(..)
                            )
                    })
                    else {
                        return ControlFlow::<()>::Continue(());
                    };
                    let declared = cx
                        .tcx
                        .fn_sig(callee)
                        .instantiate_identity()
                        .skip_norm_wip()
                        .skip_binder();
                    for (position, argument) in arguments.iter().enumerate() {
                        if let ExprKind::Path(ref path) = argument.kind
                            && let Res::Def(DefKind::Fn | DefKind::AssocFn, function) =
                                results.qpath_res(path, argument.hir_id)
                            && let Some(local) = function.as_local()
                            && declared
                                .inputs()
                                .get(position.saturating_add(receivers))
                                .is_some_and(|input| matches!(input.kind(), rustc_ty::FnPtr(..)))
                        {
                            let _fresh = fixed.insert(local);
                        }
                    }
                    ControlFlow::<()>::Continue(())
                });
        }
        Self(fixed)
    }

    /// Whether a function pointer of another crate fixes the signature of
    /// `function`.
    ///
    /// # Specification
    /// trivial.
    pub fn fixes(
        &self,
        function: LocalDefId,
    ) -> ForeignFixed
    {
        ForeignFixed(self.0.contains(&function))
    }
}

/// Whether a function pointer of another crate fixes a signature.
#[repr(transparent)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ForeignFixed(pub bool);
