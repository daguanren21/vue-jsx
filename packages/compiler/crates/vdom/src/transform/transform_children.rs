use oxc_allocator::TakeIn;
use oxc_ast::ast::JSXChild;
use oxc_span::GetSpan;

use crate::transform::TransformContext;

use common::{ast::RootNode, directive::Directives, text::is_empty_text};

/// # SAFETY
pub unsafe fn transform_children<'a>(
  directives: &Directives,
  node: &mut JSXChild<'a>,
  context: &TransformContext<'a>,
) {
  unsafe {
    let is_fragment_or_component =
      matches!(node, JSXChild::Fragment(_)) || directives.is_template || directives.is_component;

    if !matches!(&node, JSXChild::Element(_)) && !is_fragment_or_component {
      return;
    }

    let node_span = node.span();
    let children = match node {
      JSXChild::Element(node) => &mut node.children,
      JSXChild::Fragment(node) => &mut node.children,
      _ => unreachable!(),
    } as *mut oxc_allocator::Vec<JSXChild>;
    let mut has_spread = false;
    let mut has_text_like = false;
    let mut i = 0;
    while i < (&*children).len() {
      // Vapor inlines a shorthand `<>` fragment into its parent's children, so SSR has to
      // do the same: a vdom `Fragment` vnode would wrap those children in a range marker
      // that the vapor client template never claims. `v-if` / `v-for` generated fragments
      // carry an inverted span and stay as blocks. The synthetic root must
      // keep its one return value: flattening it would discard all but the
      // first child, and a spread cannot be emitted outside a list.
      if context.options.ssr
        && !RootNode::is_root(node)
        && let JSXChild::Fragment(fragment) = &mut (&mut *children)[i]
        && fragment.span.end > fragment.span.start
      {
        let inner = fragment.children.take_in(&context.allocator);
        (&mut *children).splice(i..i + 1, inner);
        continue;
      }
      if is_empty_text(&(&*children)[i]) {
        (&mut *children).remove(i);
        continue;
      }
      let child = &mut (&mut *children)[i];
      if context.options.optimize && matches!(child, JSXChild::Spread(_)) {
        has_spread = true;
      }
      if matches!(child, JSXChild::Text(_) | JSXChild::ExpressionContainer(_)) {
        has_text_like = true;
      }
      context.transform_node(child, Some(node));
      i += 1;
    }
    if has_spread || has_text_like {
      let mut states = context.children_state.borrow_mut();
      let state = states.entry(node_span).or_default();
      state.has_spread |= has_spread;
      state.has_text_like |= has_text_like;
    }
  }
}
