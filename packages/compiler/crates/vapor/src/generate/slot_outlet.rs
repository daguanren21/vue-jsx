use common::expression::gen_getter;
use common::patch_flag::VaporSlotFlags;
use napi::bindgen_prelude::Either3;
use oxc_allocator::ArenaVec;
use oxc_ast::ast::{
  Argument, BindingPattern, Expression, Statement, Str, VariableDeclaration,
  VariableDeclarationKind, VariableDeclarator,
};

use oxc_span::SPAN;

use crate::generate::CodegenContext;
use crate::generate::block::{SlotTemplates, gen_block, mark_slot_root_operations};
use crate::generate::component::{gen_component_object_props, is_static_props};
use crate::generate::expression::gen_expression;
use crate::ir::component::IRProps;
use crate::ir::index::{BlockIRNode, SlotOutletIRNode};

pub fn gen_slot_outlet<'a>(
  statements: &mut oxc_allocator::Vec<'a, Statement<'a>>,
  oper: SlotOutletIRNode<'a>,
  context: &'a CodegenContext<'a>,
  context_block: &'a mut BlockIRNode<'a>,
) {
  let ast = context.ast;
  let SlotOutletIRNode {
    id,
    name,
    has_ref,
    fallback,
    props,
    flags,
    ..
  } = oper;

  let helper_name = if has_ref {
    "_createRefSlot"
  } else if !matches!(&name, Expression::StringLiteral(_)) && fallback.is_some() {
    "_createDynamicSlot"
  } else {
    "_createSlot"
  };

  let has_fallback = fallback.is_some();
  let fallback_arg = if let Some(mut fallback) = fallback {
    if *context.in_slot_block.borrow() {
      // Forwarded fallback validity affects the owning slot's exposed branch;
      mark_slot_root_operations(&mut fallback, context);
    }
    Some(gen_block(
      fallback,
      context,
      context_block,
      ArenaVec::new_in(ast),
      SlotTemplates::Untracked,
    ))
  } else {
    None
  };

  let props_empty = props.is_empty();
  let mut const_decls: Vec<Statement<'a>> = Vec::new();
  let props_arg = if !props_empty {
    gen_slot_props(props, flags, context, &mut const_decls)
  } else {
    None
  };

  let name_arg: Option<Argument<'a>> = if matches!(&name, Expression::StringLiteral(name) if name.value == "default")
    && props_empty
    && !has_fallback
    && flags == 0
  {
    None
  } else if let Expression::StringLiteral(name) = name {
    Some(Expression::new_string_literal(SPAN, name.value, None, ast).into())
  } else {
    Some(gen_getter(gen_expression(name, context, None, false), ast).into())
  };

  let mut arguments: ArenaVec<'a, Argument<'a>> = ArenaVec::new_in(ast);
  if let Some(arg) = name_arg {
    arguments.push(arg);
  }
  if let Some(arg) = props_arg {
    arguments.push(arg.into());
  } else if has_fallback || flags > 0 {
    arguments.push(Expression::new_null_literal(SPAN, ast).into());
  }
  if let Some(arg) = fallback_arg {
    arguments.push(arg.into());
  } else if flags > 0 {
    arguments.push(Expression::new_null_literal(SPAN, ast).into());
  }
  if flags > 0 {
    arguments.push(Expression::new_numeric_literal(SPAN, flags as f64, None, ast).into());
  }

  for stmt in const_decls {
    statements.push(stmt);
  }
  statements.push(Statement::VariableDeclaration(VariableDeclaration::boxed(
    SPAN,
    VariableDeclarationKind::Const,
    ArenaVec::from_value_in(
      VariableDeclarator::new(
        SPAN,
        BindingPattern::new_binding_identifier(
          SPAN,
          Str::from_str_in(&format!("_n{}", id), ast),
          ast,
        ),
        None,
        Some(Expression::new_call_expression(
          SPAN,
          Expression::new_identifier(
            SPAN,
            Str::from_str_in(context.options.helper(helper_name), ast),
            ast,
          ),
          None,
          arguments,
          false,
          ast,
        )),
        false,
        ast,
      ),
      ast,
    ),
    false,
    ast,
  )));
}

fn gen_slot_props<'a>(
  props: Vec<IRProps<'a>>,
  flags: i32,
  context: &'a CodegenContext<'a>,
  const_decls: &mut Vec<Statement<'a>>,
) -> Option<Expression<'a>> {
  if props.is_empty() {
    return None;
  }
  let ast = context.ast;
  if flags & VaporSlotFlags::DynamicProps as i32 == 0 {
    let Some(Either3::A(fixed_props)) = props.into_iter().next() else {
      return None;
    };
    if fixed_props.is_empty() {
      return None;
    }
    let is_static = is_static_props(&fixed_props, context);
    let obj = gen_component_object_props(fixed_props, context, const_decls, !is_static);
    return Some(if is_static {
      obj
    } else {
      gen_getter(
        Expression::new_parenthesized_expression(SPAN, obj, ast),
        ast,
      )
    });
  }

  let first_is_array = matches!(props.first(), Some(Either3::A(_)));
  let first_has_dynamic_key = matches!(
    props.first(),
    Some(Either3::A(group))
      if group
        .iter()
        .any(|prop| !matches!(prop.key, Expression::StringLiteral(_)) && !prop.handler)
  );
  let first_is_handler = matches!(props.first(), Some(Either3::C(dynamic)) if dynamic.handler);

  let call = |name: &'a str, args: Vec<Argument<'a>>| {
    Expression::new_call_expression(
      SPAN,
      Expression::new_identifier(
        SPAN,
        Str::from_str_in(context.options.helper(name), ast),
        ast,
      ),
      None,
      ArenaVec::from_iter_in(args, ast),
      false,
      ast,
    )
  };
  let mut groups = Vec::with_capacity(props.len());
  for group in props {
    groups.push(match group {
      Either3::A(group) => gen_component_object_props(group, context, const_decls, true),
      Either3::B(prop) => gen_component_object_props(vec![prop], context, const_decls, true),
      Either3::C(dynamic) => {
        let value = gen_expression(dynamic.value, context, None, false);
        if dynamic.handler {
          call("_toHandlers", vec![value.into()])
        } else {
          value
        }
      }
    });
  }
  let value = if groups.len() > 1 {
    // mergeProps normalizes class and style itself
    call("_mergeProps", groups.into_iter().map(Into::into).collect())
  } else {
    let first = groups.remove(0);
    if first_is_array {
      if first_has_dynamic_key {
        call("_normalizeProps", vec![first.into()])
      } else {
        Expression::new_parenthesized_expression(SPAN, first, ast)
      }
    } else if !first_is_handler {
      call(
        "_normalizeProps",
        vec![call("_guardReactiveProps", vec![first.into()]).into()],
      )
    } else {
      first
    }
  };
  Some(gen_getter(value, ast))
}
