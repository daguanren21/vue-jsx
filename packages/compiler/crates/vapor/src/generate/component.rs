use oxc_allocator::{ArenaVec, CloneIn, GetAllocator};
use oxc_ast::ast::{
  Argument, ArrayExpressionElement, BinaryOperator, BindingPattern, Expression, IdentifierName,
  MemberExpression, ObjectPropertyKind, PropertyKey, Statement, Str, UnaryOperator,
  VariableDeclaration, VariableDeclarationKind, VariableDeclarator,
};
use std::borrow::Cow;

use common::check::is_constant_node;
use common::directive::Modifiers;
use common::directive::get_modifier_prop_name;
use common::expression::gen_getter;
use common::patch_flag::VaporComponentFlags;
use common::text::camelize;
use common::text::to_valid_asset_id;
use indexmap::IndexMap;
use napi::bindgen_prelude::Either3;

use oxc_ast::builder::AstBuilder;
use oxc_span::SPAN;

use crate::generate::CodegenContext;
use crate::generate::directive::gen_directive_modifiers;
use crate::generate::event::gen_event_handler;
use crate::generate::event::get_unique_handler_name;
use crate::generate::event::is_function_expression;
use crate::generate::event::is_hoistable_handler;
use crate::generate::expression::gen_expression;
use crate::generate::expression::gen_identifier;
use crate::generate::prop::ComponentKeys;
use crate::generate::prop::gen_dynamic_prop_names;
use crate::generate::prop::gen_prop_key;
use crate::generate::prop::gen_prop_value;
use crate::generate::prop::get_static_prop_key_name_of;
use crate::generate::prop::is_listener_prop;
use crate::generate::slot::gen_raw_slots;
use crate::generate::v_model::gen_model_handler;
use crate::ir::component::IRProp;
use crate::ir::component::IRProps;
use crate::ir::component::IRPropsStatic;
use crate::ir::index::BlockIRNode;
use crate::ir::index::CreateComponentIRNode;
use crate::transform::transform_element::{is_keep_alive_tag, is_transition_host};

pub fn gen_create_component<'a>(
  statements: &mut oxc_allocator::Vec<'a, Statement<'a>>,
  operation: CreateComponentIRNode<'a>,
  context: &'a CodegenContext<'a>,
  context_block: &'a mut BlockIRNode<'a>,
) {
  let ast = context.ast;
  let CreateComponentIRNode {
    tag,
    tag_span,
    root,
    props,
    slots,
    once,
    id,
    asset,
    use_create_element,
    custom_element,
    ns,
    wrapper_ns,
    ..
  } = operation;

  let is_built_in = !use_create_element
    && !asset
    && (is_transition_host(tag)
      || is_keep_alive_tag(tag)
      || matches!(tag, "Teleport" | "VaporTeleport" | "Suspense" | "suspense"));

  let tag: Expression<'a> = if use_create_element {
    Expression::new_string_literal(SPAN, Str::from_str_in(tag, ast), None, ast).into()
  } else if asset {
    Expression::new_identifier(
      SPAN,
      Str::from_str_in(&to_valid_asset_id(tag, "component"), ast),
      ast,
    )
    .into()
  } else if let Some((ns, rest)) = tag.split_once('.') {
    let mut expression = gen_identifier(ns, context, tag_span, None);
    for part in rest.split('.') {
      expression = MemberExpression::new_static_member_expression(
        SPAN,
        expression,
        IdentifierName::new(SPAN, part, ast),
        false,
        ast,
      )
      .into();
    }
    expression.into()
  } else {
    gen_expression(
      Expression::new_identifier(tag_span, Str::from_str_in(tag, ast), ast),
      context,
      None,
      false,
    )
    .into()
  };

  let has_dynamic_keys =
    props.len() > 1 || (props.len() == 1 && !matches!(props[0], Either3::A(_)));

  let _context_block = context_block as *mut BlockIRNode;
  let mut slot_declarations = Vec::new();
  let raw_slots = gen_raw_slots(
    slots,
    context,
    unsafe { &mut *_context_block },
    &mut slot_declarations,
    !is_built_in,
  );

  let mut const_decls: Vec<Statement<'a>> = Vec::new();
  let mut raw_props = gen_component_props(
    props,
    use_create_element,
    custom_element,
    context,
    &mut const_decls,
    has_dynamic_keys,
  );

  // the hint rides on the props: a group with none of its own gets no hint
  if let Some((ns, wrapper_tag)) = wrapper_ns
    && let Some(props) = raw_props
  {
    let mut arguments = ArenaVec::new_in(ast);
    arguments.push(props.into());
    arguments.push(Expression::new_numeric_literal(SPAN, ns as f64, None, ast).into());
    if let Some(wrapper_tag) = wrapper_tag {
      arguments.push(
        Expression::new_string_literal(SPAN, Str::from_str_in(wrapper_tag, ast), None, ast).into(),
      );
    }
    raw_props = Some(call_helper_with_arguments(context, "_setTagNs", arguments));
  }

  let flags_arg = gen_component_flags(root, once, has_dynamic_keys, false, false, ns, ast);
  let once_arg = once.then(|| Expression::new_boolean_literal(SPAN, true, ast));
  // The component/plain-element helpers may fall back to a plain element at
  // runtime, which needs the surrounding namespace (1 = SVG, 2 = MathML).
  // HTML (0) is the default, so it is omitted to keep output minimal.
  let ns_arg = (use_create_element && ns != 0)
    .then(|| Expression::new_numeric_literal(SPAN, ns as f64, None, ast));

  let mut arguments: ArenaVec<'a, Argument<'a>> = ArenaVec::new_in(ast);
  arguments.push(tag.into());
  let optional_args = [raw_props, raw_slots, flags_arg, once_arg, ns_arg];
  if let Some(last) = optional_args.iter().rposition(|arg| arg.is_some()) {
    for arg in optional_args.into_iter().take(last + 1) {
      match arg {
        Some(arg) => arguments.push(arg.into()),
        None => arguments.push(Expression::new_null_literal(SPAN, ast).into()),
      }
    }
  }

  for stmt in const_decls {
    statements.push(stmt);
  }
  if !slot_declarations.is_empty() {
    statements.push(Statement::VariableDeclaration(VariableDeclaration::boxed(
      SPAN,
      VariableDeclarationKind::Let,
      ArenaVec::from_iter_in(
        slot_declarations.iter().map(|name| {
          VariableDeclarator::new(
            SPAN,
            BindingPattern::new_binding_identifier(SPAN, Str::from_str_in(name, ast), ast),
            None,
            None,
            false,
            ast,
          )
        }),
        ast,
      ),
      false,
      ast,
    )));
  }
  let helper_name = if use_create_element {
    if custom_element {
      "_createCustomElement"
    } else {
      "_createPlainElement"
    }
  } else {
    "_createComponent"
  };
  statements.push(Statement::VariableDeclaration(VariableDeclaration::boxed(
    SPAN,
    VariableDeclarationKind::Const,
    ArenaVec::from_value_in(
      VariableDeclarator::new(
        SPAN,
        BindingPattern::new_binding_identifier(
          SPAN,
          Str::from_str_in(&format!("_n{id}"), ast),
          ast,
        ),
        None,
        Some(call_helper_with_arguments(context, helper_name, arguments)),
        false,
        ast,
      ),
      ast,
    ),
    false,
    ast,
  )));
}

fn call_helper<'a>(
  context: &'a CodegenContext<'a>,
  name: &'a str,
  args: Vec<Expression<'a>>,
) -> Expression<'a> {
  let ast = context.ast;
  let mut arguments = ArenaVec::new_in(ast);
  for arg in args {
    arguments.push(arg.into());
  }
  call_helper_with_arguments(context, name, arguments)
}

fn call_helper_with_arguments<'a>(
  context: &'a CodegenContext<'a>,
  name: &'a str,
  arguments: ArenaVec<'a, Argument<'a>>,
) -> Expression<'a> {
  let ast = context.ast;
  Expression::new_call_expression(
    SPAN,
    Expression::new_identifier(
      SPAN,
      Str::from_str_in(context.options.helper(name), ast),
      ast,
    ),
    None,
    arguments,
    false,
    ast,
  )
}

fn property<'a>(
  key: PropertyKey<'a>,
  value: Expression<'a>,
  ast: &'a AstBuilder<'a>,
) -> ObjectPropertyKind<'a> {
  let computed = key.is_expression();
  ObjectPropertyKind::new_object_property(SPAN, key, value, computed, ast)
}

fn static_property<'a>(
  name: &str,
  value: Expression<'a>,
  ast: &'a AstBuilder<'a>,
) -> ObjectPropertyKind<'a> {
  property(
    PropertyKey::new_static_identifier(SPAN, Str::from_str_in(name, ast), ast),
    value,
    ast,
  )
}

fn object_expression<'a>(
  entries: Vec<ObjectPropertyKind<'a>>,
  ast: &'a AstBuilder<'a>,
) -> Expression<'a> {
  Expression::new_object_expression(SPAN, ArenaVec::from_iter_in(entries, ast), ast)
}

fn const_declaration<'a>(
  name: String,
  init: Expression<'a>,
  ast: &'a AstBuilder<'a>,
) -> Statement<'a> {
  Statement::VariableDeclaration(VariableDeclaration::boxed(
    SPAN,
    VariableDeclarationKind::Const,
    ArenaVec::from_value_in(
      VariableDeclarator::new(
        SPAN,
        BindingPattern::new_binding_identifier(SPAN, Str::from_str_in(&name, ast), ast),
        None,
        Some(init),
        false,
        ast,
      ),
      ast,
    ),
    false,
    ast,
  ))
}

fn gen_component_flags<'a>(
  root: i32,
  once: bool,
  has_dynamic_keys: bool,
  is_dynamic: bool,
  slot_root: bool,
  ns: i32,
  ast: &'a AstBuilder<'a>,
) -> Option<Expression<'a>> {
  let mut flags = 0;
  if root & VaporComponentFlags::SINGLE_ROOT as i32 != 0 {
    flags |= VaporComponentFlags::SINGLE_ROOT as i32;
  }
  if root & VaporComponentFlags::WITH_COMMENTS as i32 != 0 {
    flags |= VaporComponentFlags::WITH_COMMENTS as i32;
  }
  if root & VaporComponentFlags::SLOT_SINGLE_ROOT as i32 != 0 {
    flags |= VaporComponentFlags::SLOT_SINGLE_ROOT as i32;
  }
  if has_dynamic_keys {
    flags |= VaporComponentFlags::DYNAMIC_PROPS as i32;
  }
  if is_dynamic {
    if once {
      flags |= VaporComponentFlags::ONCE as i32;
    }
    if slot_root {
      flags |= VaporComponentFlags::SLOT_ROOT as i32;
    }
    if ns == 1 {
      flags |= VaporComponentFlags::NS_SVG as i32;
    } else if ns == 2 {
      flags |= VaporComponentFlags::NS_MATHML as i32;
    }
  }
  if flags == 0 {
    None
  } else {
    Some(Expression::new_identifier(
      SPAN,
      Str::from_str_in(&flags.to_string(), ast),
      ast,
    ))
  }
}

fn extract_key_meta<'a>(
  props: &[IRProp<'a>],
  context: &'a CodegenContext<'a>,
) -> Option<Expression<'a>> {
  for prop in props {
    if matches!(&prop.key, Expression::StringLiteral(key) if key.value == "key")
      && !prop.handler
      && prop.values.len() == 1
      && is_constant_node(&prop.values[0])
    {
      return Some(gen_prop_value(
        vec![prop.values[0].clone_in(context.ast.allocator())],
        context,
      ));
    }
  }
  None
}

fn attach_factory_meta<'a>(
  fn_expr: Expression<'a>,
  key_meta: Option<Expression<'a>>,
  hydration_keys: Option<String>,
  context: &'a CodegenContext<'a>,
) -> Expression<'a> {
  let ast = context.ast;
  let mut meta: Vec<ObjectPropertyKind<'a>> = vec![];
  if let Some(key_value) = key_meta {
    meta.push(static_property("key", key_value, ast));
  }
  if let Some(keys) = hydration_keys {
    let value = if keys == "0" {
      Expression::new_number_0(SPAN, ast)
    } else {
      Expression::new_identifier(SPAN, Str::from_str_in(&keys, ast), ast)
    };
    meta.push(static_property("_d", value, ast));
  }
  if meta.is_empty() {
    return fn_expr;
  }
  call_helper(
    context,
    "_extend",
    vec![fn_expr, object_expression(meta, ast)],
  )
}

fn gen_component_props<'a>(
  props: Vec<IRProps<'a>>,
  use_create_element: bool,
  custom_element: bool,
  context: &'a CodegenContext<'a>,
  const_decls: &mut Vec<Statement<'a>>,
  has_dynamic_keys: bool,
) -> Option<Expression<'a>> {
  if props.is_empty() {
    return None;
  }
  let ast = context.ast;
  let may_fallback_to_plain_element = !custom_element && use_create_element;
  let key_meta = if let Some(Either3::A(first)) = props.first() {
    extract_key_meta(first, context)
  } else {
    None
  };
  let hydration_keys = if may_fallback_to_plain_element {
    gen_dynamic_prop_names(
      &props,
      context,
      Some(if has_dynamic_keys {
        ComponentKeys::Dynamic
      } else {
        ComponentKeys::Fixed
      }),
    )
  } else {
    None
  };

  if !has_dynamic_keys {
    let Some(Either3::A(static_props)) = props.into_iter().next() else {
      return None;
    };
    if static_props.is_empty() {
      return None;
    }
    let all_static = static_props.iter().all(|prop| {
      if is_listener_prop(prop) {
        is_static_listener(prop, context)
      } else {
        is_direct_static_literal_prop(prop, context)
      }
    });
    let obj = gen_component_object_props(static_props, context, const_decls, !all_static);
    if all_static {
      return Some(obj);
    }
    let fn_expr = gen_getter(obj, ast);
    return Some(attach_factory_meta(
      fn_expr,
      key_meta,
      hydration_keys,
      context,
    ));
  }

  let mut merge_args: Vec<Expression<'a>> = vec![];
  for p in props {
    match p {
      Either3::A(group) => {
        if !group.is_empty() {
          merge_args.push(gen_component_object_props(
            group,
            context,
            const_decls,
            true,
          ));
        }
      }
      Either3::B(prop) => {
        if prop.model {
          let key_for_update = prop.key.clone_in(ast.allocator());
          let model_value = prop.values[0].clone_in(ast.allocator());
          let model_modifiers = prop.model_modifiers.clone();
          let mut entries = vec![gen_prop_property(prop, context, false, false)];
          let key_expr = gen_expression(
            key_for_update.clone_in(ast.allocator()),
            context,
            None,
            false,
          );
          let on_update_key = Expression::new_binary_expression(
            SPAN,
            Expression::new_string_literal(SPAN, Str::new_const("onUpdate:"), None, ast),
            BinaryOperator::Addition,
            key_expr,
            ast,
          );
          entries.push(property(
            on_update_key.into(),
            gen_model_handler(model_value, context),
            ast,
          ));
          if let Some(model_modifiers) = model_modifiers
            && !model_modifiers.is_empty()
          {
            let mod_name = context.get_unique_local_name("_m");
            let modifiers_val =
              Expression::ObjectExpression(gen_directive_modifiers(model_modifiers, ast));
            const_decls.push(const_declaration(mod_name.clone(), modifiers_val, ast));
            let mod_key_expr = Expression::new_binary_expression(
              SPAN,
              gen_expression(key_for_update, context, None, false),
              BinaryOperator::Addition,
              Expression::new_string_literal(SPAN, Str::new_const("Modifiers"), None, ast),
              ast,
            );
            entries.push(property(
              mod_key_expr.into(),
              Expression::new_identifier(SPAN, Str::from_str_in(&mod_name, ast), ast),
              ast,
            ));
          }
          merge_args.push(object_expression(entries, ast));
        } else {
          merge_args.push(object_expression(
            vec![gen_prop_property(prop, context, false, false)],
            ast,
          ));
        }
      }
      Either3::C(dynamic) => {
        let expr = gen_expression(dynamic.value, context, None, false);
        merge_args.push(if dynamic.handler {
          call_helper(context, "_toHandlers", vec![expr])
        } else {
          expr
        });
      }
    }
  }
  if merge_args.is_empty() {
    return None;
  }
  let merge = call_helper(context, "_mergeProps", merge_args);
  let fn_expr = gen_getter(merge, ast);
  Some(attach_factory_meta(
    fn_expr,
    key_meta,
    hydration_keys,
    context,
  ))
}

struct HandlerGroup<'a> {
  key_frag: PropertyKey<'a>,
  handlers: Vec<Expression<'a>>,
  index: usize,
}

fn add_handler<'a>(
  groups: &mut IndexMap<String, HandlerGroup<'a>>,
  entries: &mut Vec<Option<ObjectPropertyKind<'a>>>,
  key_name: String,
  key_frag: PropertyKey<'a>,
  handler: Expression<'a>,
) {
  if let Some(group) = groups.get_mut(&key_name) {
    group.handlers.push(handler);
    return;
  }
  let index = entries.len();
  entries.push(None);
  groups.insert(
    key_name,
    HandlerGroup {
      key_frag,
      handlers: vec![handler],
      index,
    },
  );
}

fn fill_handler_groups<'a>(
  groups: IndexMap<String, HandlerGroup<'a>>,
  entries: &mut Vec<Option<ObjectPropertyKind<'a>>>,
  ast: &'a AstBuilder<'a>,
) {
  for group in groups.into_values() {
    let value = if group.handlers.len() > 1 {
      Expression::new_array_expression(
        SPAN,
        ArenaVec::from_iter_in(group.handlers.into_iter().map(Into::into), ast),
        ast,
      )
    } else {
      group.handlers.into_iter().next().unwrap()
    };
    entries[group.index] = Some(property(group.key_frag, value, ast));
  }
}

fn gen_component_object_props<'a>(
  props: IRPropsStatic<'a>,
  context: &'a CodegenContext<'a>,
  const_decls: &mut Vec<Statement<'a>>,
  in_factory: bool,
) -> Expression<'a> {
  let ast = context.ast;
  let mut entries: Vec<Option<ObjectPropertyKind<'a>>> = vec![];
  let mut groups: IndexMap<String, HandlerGroup<'a>> = IndexMap::new();

  for prop in props {
    if is_listener_prop(&prop) {
      let key_name = get_static_prop_key_name_of(&prop, false);
      let key_content = match &prop.key {
        Expression::StringLiteral(key) => key.value.as_str().unwrap_or_default().to_string(),
        _ => String::new(),
      };
      let runtime_camelize = prop.runtime_camelize;
      let modifier = prop.modifier;
      let handler_flag = prop.handler;
      let options = prop
        .handler_modifiers
        .as_ref()
        .map(|modifiers| modifiers.options.clone())
        .unwrap_or_default();
      let (keys, non_keys) = prop
        .handler_modifiers
        .map(|modifiers| (modifiers.keys, modifiers.non_keys))
        .unwrap_or_default();
      let key_frag = gen_prop_key(
        prop.key,
        runtime_camelize,
        modifier,
        handler_flag,
        options,
        false,
        context,
      );
      let hoistable = handler_flag && is_hoistable_handler(&prop.values);
      let mut handler = if handler_flag {
        gen_event_handler(context, prop.values, &keys, &non_keys)
      } else {
        Expression::new_parenthesized_expression(SPAN, gen_prop_value(prop.values, context), ast)
      };
      if hoistable {
        let name = get_unique_handler_name(context, &format!("_on_{key_content}"));
        const_decls.push(const_declaration(name.clone(), handler, ast));
        handler = Expression::new_identifier(SPAN, Str::from_str_in(&name, ast), ast);
      }
      add_handler(&mut groups, &mut entries, key_name, key_frag, handler);
      continue;
    }

    let non_primitive = in_factory && is_non_primitive_static_literal_prop(&prop, context);
    let is_model = prop.model;
    let value_for_model = if is_model {
      Some(prop.values[0].clone_in(ast.allocator()))
    } else {
      None
    };
    let model_modifiers = prop.model_modifiers.clone();
    let key_content = match &prop.key {
      Expression::StringLiteral(key) => Some(key.value.as_str().unwrap_or_default().to_string()),
      _ => None,
    };
    let IRProp {
      key,
      to_display_string,
      modifier,
      runtime_camelize,
      handler,
      handler_modifiers,
      normalize,
      values,
      ..
    } = prop;
    let options = handler_modifiers
      .as_ref()
      .map(|modifiers| modifiers.options.clone())
      .unwrap_or_default();
    if non_primitive {
      let val = gen_prop_value(values, context);
      let const_name = context.get_unique_local_name("_p");
      const_decls.push(const_declaration(const_name.clone(), val, ast));
      let key_frag = gen_prop_key(
        key,
        runtime_camelize,
        modifier,
        handler,
        options,
        false,
        context,
      );
      entries.push(Some(property(
        key_frag,
        Expression::new_identifier(SPAN, Str::from_str_in(&const_name, ast), ast),
        ast,
      )));
    } else {
      entries.push(Some(gen_prop_property_from_parts(
        key,
        values,
        modifier,
        runtime_camelize,
        handler,
        handler_modifiers,
        normalize,
        to_display_string,
        false,
        false,
        context,
      )));
    }

    if is_model {
      let name = camelize(Cow::Borrowed(key_content.as_deref().unwrap_or_default())).into_owned();
      let key_name = format!("onUpdate:{name}");
      let key_frag = PropertyKey::new_static_identifier(
        SPAN,
        Str::from_str_in(&format!("\"{key_name}\""), ast),
        ast,
      );
      let handler_name = get_unique_handler_name(context, &format!("_on_update_{name}"));
      let handler_value = gen_model_handler(value_for_model.unwrap(), context);
      const_decls.push(const_declaration(handler_name.clone(), handler_value, ast));
      add_handler(
        &mut groups,
        &mut entries,
        key_name,
        key_frag,
        Expression::new_identifier(SPAN, Str::from_str_in(&handler_name, ast), ast),
      );
      if let Some(model_modifiers) = model_modifiers
        && !model_modifiers.is_empty()
      {
        let mod_name = context.get_unique_local_name("_m");
        let modifiers_val =
          Expression::ObjectExpression(gen_directive_modifiers(model_modifiers, ast));
        const_decls.push(const_declaration(mod_name.clone(), modifiers_val, ast));
        let mod_key = get_modifier_prop_name(key_content.as_deref().unwrap_or_default());
        entries.push(Some(static_property(
          &mod_key,
          Expression::new_identifier(SPAN, Str::from_str_in(&mod_name, ast), ast),
          ast,
        )));
      }
    }
  }

  fill_handler_groups(groups, &mut entries, ast);
  object_expression(entries.into_iter().flatten().collect(), ast)
}

pub fn gen_static_slot_props<'a>(
  props: IRPropsStatic<'a>,
  context: &'a CodegenContext<'a>,
) -> Option<Expression<'a>> {
  if props.is_empty() {
    return None;
  }
  let ast = context.ast;
  let mut entries: Vec<Option<ObjectPropertyKind<'a>>> = vec![];
  let mut groups: IndexMap<String, HandlerGroup<'a>> = IndexMap::new();

  for prop in props {
    if is_listener_prop(&prop) {
      let key_name = get_static_prop_key_name_of(&prop, false);
      let runtime_camelize = prop.runtime_camelize;
      let modifier = prop.modifier;
      let handler_flag = prop.handler;
      let options = prop
        .handler_modifiers
        .as_ref()
        .map(|modifiers| modifiers.options.clone())
        .unwrap_or_default();
      let (keys, non_keys) = prop
        .handler_modifiers
        .map(|modifiers| (modifiers.keys, modifiers.non_keys))
        .unwrap_or_default();
      let key_frag = gen_prop_key(
        prop.key,
        runtime_camelize,
        modifier,
        handler_flag,
        options,
        false,
        context,
      );
      let handler = if handler_flag {
        gen_event_handler(context, prop.values, &keys, &non_keys)
      } else {
        Expression::new_parenthesized_expression(SPAN, gen_prop_value(prop.values, context), ast)
      };
      add_handler(&mut groups, &mut entries, key_name, key_frag, handler);
      continue;
    }
    let direct = is_direct_static_literal_prop(&prop, context);
    entries.push(Some(gen_prop_property(prop, context, true, direct)));
  }

  for group in groups.into_values() {
    let handler_value = if group.handlers.len() > 1 {
      Expression::new_array_expression(
        SPAN,
        ArenaVec::from_iter_in(group.handlers.into_iter().map(Into::into), ast),
        ast,
      )
    } else {
      group.handlers.into_iter().next().unwrap()
    };
    entries[group.index] = Some(property(
      group.key_frag,
      gen_getter(handler_value, ast),
      ast,
    ));
  }
  Some(object_expression(
    entries.into_iter().flatten().collect(),
    ast,
  ))
}

fn gen_prop_property<'a>(
  prop: IRProp<'a>,
  context: &'a CodegenContext<'a>,
  is_static: bool,
  direct_static_literal: bool,
) -> ObjectPropertyKind<'a> {
  let IRProp {
    key,
    to_display_string,
    modifier,
    runtime_camelize,
    handler,
    handler_modifiers,
    normalize,
    values,
    ..
  } = prop;
  gen_prop_property_from_parts(
    key,
    values,
    modifier,
    runtime_camelize,
    handler,
    handler_modifiers,
    normalize,
    to_display_string,
    is_static,
    direct_static_literal,
    context,
  )
}

#[allow(clippy::too_many_arguments)]
fn gen_prop_property_from_parts<'a>(
  key: Expression<'a>,
  values: Vec<Expression<'a>>,
  modifier: Option<&'a str>,
  runtime_camelize: bool,
  handler: bool,
  handler_modifiers: Option<Modifiers<'a>>,
  normalize: Option<&'a str>,
  to_display_string: bool,
  is_static: bool,
  direct_static_literal: bool,
  context: &'a CodegenContext<'a>,
) -> ObjectPropertyKind<'a> {
  let ast = context.ast;
  let (keys, non_keys, options) = match handler_modifiers {
    Some(Modifiers {
      keys,
      non_keys,
      options,
    }) => (keys, non_keys, options),
    None => (vec![], vec![], vec![]),
  };
  let value = if handler {
    gen_event_handler(context, values, &keys, &non_keys)
  } else {
    let mut value = gen_prop_value(values, context);
    if let Some(normalize) = normalize {
      value = call_helper(
        context,
        if normalize == "class" {
          "_normalizeClass"
        } else {
          "_normalizeStyle"
        },
        vec![value],
      );
    }
    if to_display_string {
      value = call_helper(context, "_toDisplayString", vec![value]);
    }
    if is_static {
      if direct_static_literal {
        value
      } else {
        gen_getter(value, ast)
      }
    } else {
      value
    }
  };
  let key_frag = gen_prop_key(
    key,
    runtime_camelize,
    modifier,
    handler,
    options,
    false,
    context,
  );
  property(key_frag, value, ast)
}

/**
 * Static literal values are safe to emit directly because reading them cannot
 * touch reactive state. Keep handlers, v-model values, and dynamic expressions
 * as getter sources to preserve lazy access and merge semantics.
 */
fn is_direct_static_literal_prop<'a>(prop: &IRProp<'a>, context: &'a CodegenContext<'a>) -> bool {
  matches!(&prop.key, Expression::StringLiteral(_))
    && prop.values.len() == 1
    && !prop.handler
    && !prop.model
    && is_direct_constant_value(&prop.values[0], context)
}

fn is_direct_constant_value<'a>(value: &Expression<'a>, context: &'a CodegenContext<'a>) -> bool {
  is_direct_constant_ast(value, context)
}

fn is_direct_constant_ast<'a>(node: &Expression<'a>, context: &'a CodegenContext<'a>) -> bool {
  match node.without_parentheses().get_inner_expression() {
    Expression::ArrayExpression(node) => node.elements.iter().all(|element| match element {
      ArrayExpressionElement::Elision(_) => true,
      ArrayExpressionElement::SpreadElement(_) => false,
      element => is_direct_constant_ast(element.to_expression(), context),
    }),
    Expression::ObjectExpression(node) => node.properties.iter().all(|prop| match prop {
      ObjectPropertyKind::ObjectProperty(prop) => {
        !prop.key.is_computed() && is_direct_constant_ast(&prop.value, context)
      }
      _ => false,
    }),
    node => is_direct_template_constant_ast(node, context),
  }
}

fn is_direct_template_constant_ast<'a>(
  node: &Expression<'a>,
  context: &'a CodegenContext<'a>,
) -> bool {
  match node {
    Expression::StringLiteral(_)
    | Expression::NumericLiteral(_)
    | Expression::BooleanLiteral(_)
    | Expression::NullLiteral(_)
    | Expression::BigIntLiteral(_) => true,
    Expression::Identifier(node) => node.name == "undefined",
    Expression::UnaryExpression(node) => {
      matches!(
        node.operator,
        UnaryOperator::UnaryNegation
          | UnaryOperator::UnaryPlus
          | UnaryOperator::LogicalNot
          | UnaryOperator::Void
      ) && is_direct_template_constant_ast(&node.argument, context)
    }
    Expression::TemplateLiteral(node) => node
      .expressions
      .iter()
      .all(|expression| is_direct_template_constant_ast(expression, context)),
    _ => false,
  }
}

fn is_non_primitive_static_literal_prop<'a>(
  prop: &IRProp<'a>,
  context: &'a CodegenContext<'a>,
) -> bool {
  is_direct_static_literal_prop(prop, context)
    && matches!(
      prop.values[0].without_parentheses().get_inner_expression(),
      Expression::ObjectExpression(_) | Expression::ArrayExpression(_)
    )
}

fn is_static_listener<'a>(prop: &IRProp<'a>, context: &'a CodegenContext<'a>) -> bool {
  prop.values.iter().all(|value| {
    if prop.handler {
      is_function_expression(value)
    } else {
      is_direct_constant_value(value, context)
    }
  })
}
