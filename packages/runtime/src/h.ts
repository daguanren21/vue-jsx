import * as Vue from 'vue'
import { createComponent, createProxyComponent, isBlock, normalizeNode } from './vapor'
import type { EventHandlers } from './jsx'
import type {
  EmitFnToProps,
  ExposedToProps,
  HomomorphicOmit,
  NodeChild,
  NodeRef,
  SlotsToProps,
} from './types'
import type {
  Block,
  Fragment,
  Suspense,
  SuspenseProps,
  TeleportProps,
  VaporComponentInstance,
  VaporTeleport,
} from 'vue'

type HTMLElementEventHandler = EventHandlers<{
  [K in keyof HTMLElementEventMap as `on${Capitalize<K>}`]: HTMLElementEventMap[K]
}>

type ReservedProps = { key?: () => PropertyKey }
type RawProps = Record<string, any> & ReservedProps

type RawNodeChild = NodeChild<Block | (() => RawNodeChild)>
type RawSlot = (...args: any[]) => RawNodeChild
type RawChildren = RawNodeChild | RawSlot
type RawSlots = Record<string, RawSlot>

type VaporHType =
  | string
  | typeof Fragment
  | typeof Suspense
  | typeof VaporTeleport
  | ((...args: any[]) => any)
  | (new (...args: any[]) => VaporComponentInstance)

type ResolveProps<T> =
  T extends Record<string, any>
    ? {
        [K in keyof T]: T[K] | (() => T[K])
      }
    : T

// Props can be passed as a plain object (with function values as getters, the
// original vaporH convention) or as a factory that the runtime re-evaluates on
// updates, which also allows dynamic keys.
type PropsOrFactory<T> =
  T extends Record<string, any> ? ResolveProps<T> | (() => HomomorphicOmit<T, 'key' | 'ref'>) : T

type ResolveSlots<T> = T extends (...args: infer Args) => any
  ? (...args: Args) => RawNodeChild
  : T extends Record<string, any>
    ? {
        [K in keyof T]?: ResolveSlots<T[K]>
      }
    : RawNodeChild

type VaporHArgs<T extends VaporHType> = T extends string
  ? [
      props?: PropsOrFactory<
        RawProps & {
          ref?: NodeRef<
            T extends keyof HTMLElementTagNameMap
              ? HTMLElementTagNameMap[T]
              : Element | VaporComponentInstance
          >
        } & (T extends keyof HTMLElementTagNameMap ? HTMLElementEventHandler : {})
      > | null,
      children?: T extends keyof HTMLElementTagNameMap ? RawChildren : RawChildren | RawSlots,
    ]
  : T extends typeof Fragment
    ? [props?: ReservedProps | null, children?: RawChildren]
    : T extends typeof Suspense
      ? [props?: PropsOrFactory<RawProps & SuspenseProps> | null, children?: RawChildren | RawSlots]
      : T extends typeof VaporTeleport
        ? [props: RawProps & TeleportProps, children: RawChildren | RawSlots]
        : T extends new (...args: any[]) => infer Instance
          ? Instance extends VaporComponentInstance
            ? [
                props?: PropsOrFactory<
                  HomomorphicOmit<Instance['props'], 'ref'> &
                    ExposedToProps<
                      string extends keyof NonNullable<Instance['exposed']>
                        ? VaporComponentInstance
                        : NonNullable<Instance['exposed']>
                    >
                > | null,
                children?: SlotsToProps<Instance['slots']> extends infer SlotsProps
                  ? 'v-slots' extends keyof SlotsProps
                    ? ResolveSlots<SlotsProps['v-slots']>
                    : RawChildren | RawSlots
                  : RawChildren | RawSlots,
              ]
            : []
          : T extends (
                props: infer Props,
                ctx: {
                  slots: infer Slots extends Record<string, any>
                  expose: (exposed: infer Exposed extends Record<string, any>) => void
                  attrs: any
                  emit: infer Emit
                },
              ) => any
            ? [
                props?: PropsOrFactory<
                  Props & EmitFnToProps<Emit> & ExposedToProps<Exposed>
                > | null,
                children?: SlotsToProps<Slots> extends infer SlotsProps
                  ? 'v-slots' extends keyof SlotsProps
                    ? ResolveSlots<SlotsProps['v-slots']>
                    : RawChildren | RawSlots
                  : RawChildren | RawSlots,
              ]
            : never

// VaporComponentFlags.DYNAMIC_PROPS: a props factory may change its key set.
const DYNAMIC_PROPS = 8

/*@__NO_SIDE_EFFECTS__*/
export function vaporH<T extends VaporHType>(type: T, ...[props, children]: VaporHArgs<T>): any {
  const { props: resolvedProps, key, ref, flags } = resolveProps(props)
  const render = () => {
    const comp = createComponent(
      type as any,
      resolvedProps,
      (children
        ? typeof children === 'object' && !isBlock(children)
          ? new Proxy(children, {
              get: (target, key, receiver) =>
                createProxyComponent(Reflect.get(target, key, receiver), normalizeNode),
            })
          : {
              default:
                typeof children === 'function'
                  ? createProxyComponent(children as any, normalizeNode)
                  : () => normalizeNode(children as any),
            }
        : undefined) as any,
      flags,
    )
    if (ref) {
      const setRef = Vue.createTemplateRefSetter()
      Vue.renderEffect(() => setRef(comp as any, ref as any))
    }
    return comp
  }
  return key ? Vue.createKeyedFragment(key, render) : render()
}

const EVENT_REGEX = /^on[A-Z]/

type ResolvedProps = {
  props: Record<string, any> | (() => Record<string, any>)
  ref?: NodeRef<VaporComponentInstance>
  flags: number
} & ReservedProps

function resolveProps(props?: Record<string, any> | (() => Record<string, any>)): ResolvedProps {
  if (typeof props === 'function') {
    // A factory is re-evaluated by the runtime on every update; its key set may
    // change, so the runtime has to take the dynamic-key path.
    return { props, flags: DYNAMIC_PROPS }
  }
  const resolvedProps: ResolvedProps = { props: {}, flags: 0 }
  if (props) {
    const staticProps = resolvedProps.props as Record<string, any>
    let hasStatic = false
    let keys: string[] | undefined
    let getters: Array<() => any> | undefined
    // eslint-disable-next-line no-restricted-syntax
    for (const p in props) {
      const value = props[p]
      if (p === 'key') {
        resolvedProps.key = typeof value === 'function' ? value : () => value
      } else if (p === 'ref') {
        resolvedProps.ref = value
      } else if (typeof value === 'function' && !EVENT_REGEX.test(p)) {
        // Keep the original getter convention: a function-valued prop is
        // evaluated by the props factory, while event listeners are delivered
        // as the prop value itself.
        const getterKeys = (keys ??= [])
        const getterFns = (getters ??= [])
        getterKeys.push(p)
        getterFns.push(value)
      } else {
        staticProps[p] = value
        hasStatic = true
      }
    }
    // No getters means the static path (no effect, no allocation per update).
    // The keys are fixed, so no DYNAMIC_PROPS flag is needed here.
    if (getters) {
      const count = getters.length
      const getterKeys = keys!
      const getterFns = getters
      resolvedProps.props = () => {
        // The runtime clones the factory result only on the dynamic-key path;
        // fixed keys are updated in place, so a fresh object per evaluation is
        // required (updateFixedProps compares against the previous values).
        const resolved: Record<string, any> = hasStatic ? { ...staticProps } : {}
        for (let i = 0; i < count; i++) {
          resolved[getterKeys[i]] = getterFns[i]()
        }
        return resolved
      }
    }
    return resolvedProps
  }
  return resolvedProps
}
