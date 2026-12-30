---
aside: false
prev: false
next: false
---

# HyperScript

<script setup>
import appCode from '~/tutorial/step-14/app.tsx?raw'
import appVaporCode from '~/tutorial/step-14/app-vapor.tsx?raw'
import appVaporSolvedCode from '~/tutorial/step-14/app-vapor-solved.tsx?raw'
import { getDefaultFiles } from '~/tutorial/template'
import { ref } from 'vue'

const files = ref(getDefaultFiles())
const apps = {
  app: { 'src/App.tsx': appCode },
  solved: { 'src/App.tsx': appCode },
  vapor: { 'src/App.tsx': appVaporCode },
  vaporSolved: { 'src/App.tsx': appVaporSolvedCode },
}
</script>

<jsx-repl :files :apps prev="/zh/tutorial/step-13/" next="/zh/tutorial/step-15/">

除了 JSX 之外，`vue-jsx/vapor` 还提供了 `h` 函数，可用于手动创建 Vapor 节点。这种写法通常被称为 HyperScript，适合在你想要更细粒度地控制节点创建时使用。

## 基本用法

Vapor 的 `h()` 和 Virtual DOM 的 `h()` 类似，但如果提供了 `children` 参数，则必须显式传入 `props`。

```tsx
h(type, props?, children?)
```

例如，下面的代码会创建一个简单的 `div`：

```tsx
import { h } from 'vue-jsx/vapor'
export default () => h('div', null, 'hello')
```

## 响应式值需要用函数包裹

在 Vapor 模式下，如果你传入的是响应式值，通常需要再包一层函数，这样运行时才能追踪它的变化。

### 动态组件

对于动态组件，需要用函数返回当前组件：

```tsx
h(Fragment, null, [() => h('El' + props.type)])
```

### 动态 props

对于动态 prop，可以在普通 props 对象里用 getter 函数包裹每个值：

```tsx
h('div', { id: () => props.id })
```

也可以传入一个 props **工厂函数**：返回整份 props 对象的函数。运行时会重新求值该工厂函数，因此返回的对象里可以使用计算属性名或展开语法，props 的 key 集合也可以随更新变化：

```tsx
h('div', () => ({ id: props.id }))
h(Comp, () => ({ [name.value]: value.value }))
```

普通 props 对象里的函数值会被当作 getter 处理（事件监听器如 `onClick` 除外）。如果想传入函数作为 prop 的值，请使用工厂函数形式：

```tsx
h(Box, () => ({ formatter: (value: string) => value.toUpperCase() }))
```

### 合并 props

如果需要合并多个属性对象，可以在 props 工厂函数里返回合并后的对象：

```tsx
import { mergeProps } from 'vue'

h('div', () => mergeProps({ id: props.id }, attrs))
```

在工厂函数里直接使用对象展开也可以：

```tsx
h('div', () => ({ id: props.id, ...attrs }))
```

### ref prop

`ref` 既支持响应式变量，也支持回调函数形式。

```tsx
const divRef = shallowRef()
h('div', { ref: divRef })
h('div', { ref: (el) => (divRef.value = el) })
```

## children

`children` 可以是单个子节点，也可以是由多个子节点组成的数组：

```tsx
h('div', null, 'hello')
h('div', null, ['hello', () => world])
```

::: warning
如果需要支持水合，请用函数的形式渲染 children：`h('div', null, () => h('b', null, 'text'))`，而不是 `h('div', null, h('b', null, 'text'))`。
:::

### 默认插槽

默认插槽可以直接传入一个函数:

```tsx
h(Comp, null, (slotProps) => ['hello', () => slotProps.foo])
```

### 多个插槽

多个插槽需要传入一个对象:

```tsx
h(Comp, null, {
  default: (slotProps) => ['hello', () => slotProps.foo],
  other: () => 'other slot',
})
```

## 为什么需要包一层函数？

在 Vapor 模式下，`h()` 的参数不会像模板或 JSX 那样自动转换成响应式表达式。将值写成函数后，运行时就可以在需要时重新求值，并正确追踪依赖。

你可以把它理解成：

- 静态值：直接传
- 动态值：用 getter 函数传，或者用工厂函数返回整份 props 对象

## 什么时候使用 `h()`？

`h()` 适合这些场景：

- 你想手动控制节点的创建方式
- 你在写底层运行时逻辑
- 你需要动态生成组件、props 或 slot

## 和 JSX 的区别

在 JSX 中，很多表达式会由编译器自动转换；而在 `h()` 中，你需要更明确地告诉运行时哪些值是动态的。

例如，下面这两种写法表达的是类似的意思：

```tsx
<>{<DynamicComponent.value />}</>
```

```tsx
h(Fragment, null, [() => h(DynamicComponent.value)])
```

现在试试看 - 用函数包裹动态值，使示例中的 `h()` 调用保持响应式。

</jsx-repl>
