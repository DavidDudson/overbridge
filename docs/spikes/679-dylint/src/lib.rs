#![feature(rustc_private)]
#![warn(unused_extern_crates)]

extern crate rustc_hir;
extern crate rustc_lint;
extern crate rustc_middle;
extern crate rustc_session;
extern crate rustc_span;

use clippy_utils::diagnostics::span_lint_and_help;
use dylint_linting::{declare_lint, declare_lint_pass};
use rustc_hir::{ImplItem, ImplItemKind, Item, ItemKind};
use rustc_lint::{LateContext, LateLintPass};
use rustc_middle::ty::{self, Ty};

dylint_linting::dylint_library!();

declare_lint! {
    /// Flags a bare primitive (integer, float, `String`, `str`) anywhere in the resolved signature of
    /// an exported function, through type aliases, generic arguments and trait bounds such as
    /// `impl Into<u64>`. Trait impls are exempt: `From<u64> for Bytes` is the sanctioned conversion.
    pub PRIMITIVE_IN_PUB_API,
    Warn,
    "bare primitive in an exported signature"
}

declare_lint! {
    /// Flags an exported inherent constructor that returns `Self` directly on a type that also has a
    /// checked constructor (`TryFrom` or `FromStr`): the infallible one bypasses the invariant.
    pub PUB_INVARIANT_CTOR,
    Warn,
    "infallible public constructor beside a checked one"
}

declare_lint_pass!(Prototype => [PRIMITIVE_IN_PUB_API, PUB_INVARIANT_CTOR]);

#[unsafe(no_mangle)]
pub fn register_lints(sess: &rustc_session::Session, lint_store: &mut rustc_lint::LintStore) {
    dylint_linting::init_config(sess);
    lint_store.register_lints(&[PRIMITIVE_IN_PUB_API, PUB_INVARIANT_CTOR]);
    lint_store.register_late_lint_pass(Box::new(|_| Box::new(Prototype)));
}

fn is_primitive<'tcx>(cx: &LateContext<'tcx>, ty: Ty<'tcx>) -> bool {
    matches!(ty.kind(), ty::Int(_) | ty::Uint(_) | ty::Float(_) | ty::Str)
        || ty.ty_adt_def().is_some_and(|adt| cx.tcx.def_path_str(adt.did()).ends_with("string::String"))
}

fn signature_has_primitive<'tcx>(cx: &LateContext<'tcx>, def_id: rustc_hir::def_id::LocalDefId) -> bool {
    let sig = cx.tcx.fn_sig(def_id).instantiate_identity().skip_norm_wip().skip_binder();
    let in_sig = sig
        .inputs_and_output
        .iter()
        .flat_map(|ty| ty.walk())
        .filter_map(|arg| arg.as_type())
        .any(|ty| is_primitive(cx, ty));
    let in_bounds = cx.tcx.param_env(def_id).caller_bounds().any(|clause| {
        match clause.kind().skip_binder() {
            ty::ClauseKind::Trait(pred) => pred
                .trait_ref
                .args
                .iter()
                .skip(1)
                .flat_map(|arg| arg.walk())
                .filter_map(|arg| arg.as_type())
                .any(|ty| is_primitive(cx, ty)),
            ty::ClauseKind::Projection(pred) => {
                pred.term.as_type().is_some_and(|ty| ty.walk().filter_map(|a| a.as_type()).any(|t| is_primitive(cx, t)))
            }
            _ => false,
        }
    });
    in_sig || in_bounds
}

fn has_checked_ctor<'tcx>(cx: &LateContext<'tcx>, self_ty: Ty<'tcx>) -> bool {
    ["str::FromStr", "convert::TryFrom"].into_iter().filter_map(|path| cx.tcx.all_traits_including_private().find(|id| cx.tcx.def_path_str(*id).ends_with(path))).any(|trait_id| {
        cx.tcx.all_impls(trait_id).any(|impl_id| {
            impl_id.is_local() && cx.tcx.type_of(impl_id).instantiate_identity().skip_norm_wip() == self_ty
        })
    })
}

impl<'tcx> LateLintPass<'tcx> for Prototype {
    fn check_item(&mut self, cx: &LateContext<'tcx>, item: &'tcx Item<'tcx>) {
        if matches!(item.kind, ItemKind::Fn { .. })
            && cx.effective_visibilities.is_exported(item.owner_id.def_id)
            && signature_has_primitive(cx, item.owner_id.def_id)
        {
            span_lint_and_help(cx, PRIMITIVE_IN_PUB_API, item.span, "bare primitive in a public signature", None, "take or return a newtype (`Bytes`, `WorkspaceName`), not a primitive");
        }
    }

    fn check_impl_item(&mut self, cx: &LateContext<'tcx>, item: &'tcx ImplItem<'tcx>) {
        let ImplItemKind::Fn(..) = item.kind else { return };
        let def_id = item.owner_id.def_id;
        let impl_id = cx.tcx.local_parent(def_id);
        if matches!(cx.tcx.hir_expect_item(impl_id).kind, ItemKind::Impl(imp) if imp.of_trait.is_some()) || !cx.effective_visibilities.is_exported(def_id) {
            return;
        }
        if signature_has_primitive(cx, def_id) {
            span_lint_and_help(cx, PRIMITIVE_IN_PUB_API, item.span, "bare primitive in a public signature", None, "take or return a newtype, not a primitive");
        }
        let self_ty = cx.tcx.type_of(impl_id).instantiate_identity().skip_norm_wip();
        let output = cx.tcx.fn_sig(def_id).instantiate_identity().skip_norm_wip().skip_binder().output();
        if output == self_ty && has_checked_ctor(cx, self_ty) {
            span_lint_and_help(cx, PUB_INVARIANT_CTOR, item.span, "infallible public constructor on a type with a checked constructor", None, "drop it, or make the invariant impossible to break");
        }
    }
}

#[test]
fn ui() {
    dylint_testing::ui_test(env!("CARGO_CRATE_NAME"), "ui");
}
