import { afterEach, describe, expect, mock, test } from "bun:test";
import { MidnightWalletRegistry } from "@moonproof/wallet";

// ---------------------------------------------------------------------------
// Minimal synchronous React runtime (hooks, context, effects, refs, unmount)
// so `@moonproof/react` can be tested with `bun test` and zero DOM packages.
// ---------------------------------------------------------------------------

interface VNode {
  readonly type: unknown;
  readonly props: Record<string, unknown>;
}

interface HookEffect {
  deps: readonly unknown[] | undefined;
  create: () => void | (() => void);
  cleanup?: void | (() => void);
  pending: boolean;
}

interface ComponentNode {
  readonly kind: "component";
  readonly fn: (props: Record<string, unknown>) => unknown;
  props: Record<string, unknown>;
  hooks: unknown[];
  effects: HookEffect[];
  child: MountedNode | null;
}

interface HostNode {
  readonly kind: "host";
  readonly tag: string;
  readonly el: Record<string, unknown>;
  ref: { current: unknown } | null;
  children: Array<MountedNode | null>;
}

interface ProviderNode {
  readonly kind: "provider";
  readonly ctx: ContextBox<unknown>;
  value: unknown;
  children: Array<MountedNode | null>;
}

interface FragmentNode {
  readonly kind: "fragment";
  children: Array<MountedNode | null>;
}

type MountedNode = ComponentNode | HostNode | ProviderNode | FragmentNode;

interface ContextBox<T> {
  readonly defaultValue: T;
  readonly stack: T[];
  readonly Provider: (props: { value: T; children?: unknown }) => VNode;
}

const FRAGMENT = Symbol("Fragment");
const PROVIDER_TAG = Symbol("ContextProvider");

let activeComponent: ComponentNode | null = null;
let activeHookIndex = 0;
let activeRoot: TestRoot | null = null;
let renderScheduled = false;

function depsEqual(
  prev: readonly unknown[] | undefined,
  next: readonly unknown[] | undefined,
): boolean {
  if (prev === undefined || next === undefined) return false;
  if (prev.length !== next.length) return false;
  for (let i = 0; i < prev.length; i++) {
    if (!Object.is(prev[i], next[i])) return false;
  }
  return true;
}

function scheduleRerender(): void {
  renderScheduled = true;
}

const reactMock = {
  Fragment: FRAGMENT,
  createElement(type: unknown, props?: Record<string, unknown> | null, ...children: unknown[]): VNode {
    const merged: Record<string, unknown> = { ...(props ?? {}) };
    if (children.length === 1) {
      merged.children = children[0];
    } else if (children.length > 1) {
      merged.children = children;
    }
    return { type, props: merged };
  },
  createContext<T>(defaultValue: T): ContextBox<T> {
    const Provider = Object.assign(
      (props: { value: T; children?: unknown }) => ({
        type: PROVIDER_TAG,
        props: { __ctx: box, value: props.value, children: props.children },
      }),
      { __isContextProvider: true as const },
    );
    const box: ContextBox<T> = {
      defaultValue,
      stack: [],
      Provider,
    };
    return box;
  },
  useContext<T>(ctx: ContextBox<T>): T {
    return ctx.stack.length > 0 ? ctx.stack[ctx.stack.length - 1]! : ctx.defaultValue;
  },
  useState<S>(initial: S | (() => S)): [S, (next: S | ((prev: S) => S)) => void] {
    const node = activeComponent!;
    const idx = activeHookIndex++;
    if (!(idx in node.hooks)) {
      node.hooks[idx] = typeof initial === "function" ? (initial as () => S)() : initial;
    }
    const setState = (next: S | ((prev: S) => S)): void => {
      const prev = node.hooks[idx] as S;
      const resolved = typeof next === "function" ? (next as (p: S) => S)(prev) : next;
      if (!Object.is(prev, resolved)) {
        node.hooks[idx] = resolved;
        scheduleRerender();
      }
    };
    return [node.hooks[idx] as S, setState];
  },
  useRef<T>(initial: T): { current: T } {
    const node = activeComponent!;
    const idx = activeHookIndex++;
    if (!(idx in node.hooks)) {
      node.hooks[idx] = { current: initial };
    }
    return node.hooks[idx] as { current: T };
  },
  useMemo<T>(factory: () => T, deps: readonly unknown[]): T {
    const node = activeComponent!;
    const idx = activeHookIndex++;
    const prev = node.hooks[idx] as { value: T; deps: readonly unknown[] } | undefined;
    if (prev !== undefined && depsEqual(prev.deps, deps)) {
      return prev.value;
    }
    const value = factory();
    node.hooks[idx] = { value, deps };
    return value;
  },
  useCallback<T extends (...args: never[]) => unknown>(fn: T, deps: readonly unknown[]): T {
    return reactMock.useMemo(() => fn, deps);
  },
  useEffect(create: () => void | (() => void), deps?: readonly unknown[]): void {
    const node = activeComponent!;
    const idx = activeHookIndex++;
    const prev = node.hooks[idx] as HookEffect | undefined;
    if (prev === undefined) {
      const eff: HookEffect = { deps, create, pending: true };
      node.hooks[idx] = eff;
      node.effects.push(eff);
    } else if (!depsEqual(prev.deps, deps)) {
      prev.deps = deps;
      prev.create = create;
      prev.pending = true;
    }
  },
  useSyncExternalStore<S>(
    subscribe: (onStoreChange: () => void) => () => void,
    getSnapshot: () => S,
  ): S {
    const [, forceUpdate] = reactMock.useState(0);
    reactMock.useEffect(() => subscribe(() => forceUpdate((n) => n + 1)), [subscribe]);
    return getSnapshot();
  },
};

// Track all mounted Shadow DOM wallet-ui handles and their live props.
interface MountedModalRecord {
  readonly kind: "dialog" | "picker";
  open: boolean;
  onOpenChange: (open: boolean) => void;
  unmounted: boolean;
}

const mountedRecords: MountedModalRecord[] = [];

const walletUiMock = {
  mountConnectDialog(_el: unknown, initialProps: { open: boolean; onOpenChange: (open: boolean) => void }) {
    const record: MountedModalRecord = {
      kind: "dialog",
      open: initialProps.open,
      onOpenChange: initialProps.onOpenChange,
      unmounted: false,
    };
    mountedRecords.push(record);
    const unmount = (() => {
      record.unmounted = true;
    }) as (() => void) & { update(next: Partial<typeof initialProps>): void };
    unmount.update = (next) => {
      if (next.open !== undefined) record.open = next.open;
      if (next.onOpenChange !== undefined) record.onOpenChange = next.onOpenChange;
    };
    return unmount;
  },
  mountConnectButton(
    _el: unknown,
    initialProps: { connectOpen?: boolean; onConnectOpenChange?: (open: boolean) => void },
  ) {
    const record: MountedModalRecord = {
      kind: "picker",
      open: Boolean(initialProps.connectOpen),
      onOpenChange: initialProps.onConnectOpenChange ?? (() => {}),
      unmounted: false,
    };
    mountedRecords.push(record);
    const unmount = (() => {
      record.unmounted = true;
    }) as (() => void) & { update(next: Partial<typeof initialProps>): void };
    unmount.update = (next) => {
      if (next.connectOpen !== undefined) record.open = next.connectOpen;
      if (next.onConnectOpenChange !== undefined) record.onOpenChange = next.onConnectOpenChange;
    };
    return unmount;
  },
};

mock.module("react", () => reactMock);
mock.module("@moonproof/wallet-ui", () => walletUiMock);

const { MoonproofProvider, ConnectButton, ConnectModal, useMoonproof } = await import(
  "../src/index.js"
);

function normalizeChildren(input: unknown): Array<VNode | null> {
  if (
    input === null ||
    input === undefined ||
    typeof input === "boolean" ||
    typeof input === "string" ||
    typeof input === "number"
  ) {
    return [];
  }
  if (Array.isArray(input)) {
    return input.map((item) =>
      item === null ||
      item === undefined ||
      typeof item === "boolean" ||
      typeof item === "string" ||
      typeof item === "number"
        ? null
        : (item as VNode),
    );
  }
  return [input as VNode];
}

function unmountTree(node: MountedNode | null): void {
  if (node === null) return;
  if (node.kind === "component") {
    unmountTree(node.child);
    for (const eff of node.effects) {
      if (typeof eff.cleanup === "function") eff.cleanup();
      eff.cleanup = undefined;
    }
  } else if (node.kind === "host") {
    for (const child of node.children) unmountTree(child);
    if (node.ref !== null) node.ref.current = null;
  } else {
    for (const child of node.children) unmountTree(child);
  }
}

function reconcile(prev: MountedNode | null, next: VNode | null): MountedNode | null {
  if (next === null) {
    unmountTree(prev);
    return null;
  }

  if (next.type === FRAGMENT) {
    const prevChildren = prev?.kind === "fragment" ? prev.children : [];
    if (prev !== null && prev.kind !== "fragment") unmountTree(prev);
    const nextList = normalizeChildren(next.props.children);
    const mounted = reconcileList(prevChildren, nextList);
    return { kind: "fragment", children: mounted };
  }

  if (next.type === PROVIDER_TAG) {
    const ctx = next.props.__ctx as ContextBox<unknown>;
    const value = next.props.value;
    const prevChildren = prev?.kind === "provider" && prev.ctx === ctx ? prev.children : [];
    if (prev !== null && (prev.kind !== "provider" || prev.ctx !== ctx)) unmountTree(prev);
    ctx.stack.push(value);
    try {
      const nextList = normalizeChildren(next.props.children);
      const mounted = reconcileList(prevChildren, nextList);
      return { kind: "provider", ctx, value, children: mounted };
    } finally {
      ctx.stack.pop();
    }
  }

  if (typeof next.type === "string") {
    const reuse = prev?.kind === "host" && prev.tag === next.type;
    if (!reuse) unmountTree(prev);
    const el = reuse ? prev.el : { tagName: next.type };
    const ref = (next.props.ref as { current: unknown } | undefined) ?? null;
    if (ref !== null) ref.current = el;
    const nextList = normalizeChildren(next.props.children);
    const children = reconcileList(reuse ? prev.children : [], nextList);
    return { kind: "host", tag: next.type, el, ref, children };
  }

  if (typeof next.type === "function") {
    const fn = next.type as ((props: Record<string, unknown>) => unknown) & {
      __isContextProvider?: boolean;
    };
    if (fn.__isContextProvider) {
      return reconcile(prev, fn(next.props) as VNode);
    }

    const reuse = prev?.kind === "component" && prev.fn === fn;
    if (!reuse) unmountTree(prev);
    const node: ComponentNode = reuse
      ? prev
      : { kind: "component", fn, props: next.props, hooks: [], effects: [], child: null };
    node.props = next.props;

    const prevComp = activeComponent;
    const prevIdx = activeHookIndex;
    activeComponent = node;
    activeHookIndex = 0;
    let rendered: unknown;
    try {
      rendered = fn(next.props);
    } finally {
      activeComponent = prevComp;
      activeHookIndex = prevIdx;
    }

    const childVNodes = normalizeChildren(rendered);
    const nextChild: VNode | null =
      childVNodes.length === 0
        ? null
        : childVNodes.length === 1
          ? childVNodes[0]!
          : { type: FRAGMENT, props: { children: childVNodes } };
    node.child = reconcile(node.child, nextChild);
    return node;
  }

  return null;
}

function reconcileList(
  prev: Array<MountedNode | null>,
  next: Array<VNode | null>,
): Array<MountedNode | null> {
  const out: Array<MountedNode | null> = [];
  const max = Math.max(prev.length, next.length);
  for (let i = 0; i < max; i++) {
    const p = prev[i] ?? null;
    const n = next[i] ?? null;
    out.push(reconcile(p, n));
  }
  return out;
}

function flushEffects(node: MountedNode | null): void {
  if (node === null) return;
  if (node.kind === "component") {
    // Child effects run before parent effects, matching React.
    flushEffects(node.child);
    for (const eff of node.effects) {
      if (eff.pending) {
        eff.pending = false;
        if (typeof eff.cleanup === "function") eff.cleanup();
        eff.cleanup = eff.create();
      }
    }
  } else {
    for (const child of node.children) flushEffects(child);
  }
}

class TestRoot {
  private tree: MountedNode | null = null;
  private currentElement: VNode | null = null;

  render(element: VNode): void {
    this.currentElement = element;
    activeRoot = this;
    this.commit();
  }

  commit(): void {
    let guard = 0;
    do {
      renderScheduled = false;
      this.tree = reconcile(this.tree, this.currentElement);
      flushEffects(this.tree);
      if (++guard > 20) throw new Error("Too many re-renders in test harness");
    } while (renderScheduled);
  }

  unmount(): void {
    unmountTree(this.tree);
    this.tree = null;
    this.currentElement = null;
    if (activeRoot === this) activeRoot = null;
  }
}

function act(fn: () => void): void {
  fn();
  activeRoot?.commit();
}

function activeRecords(): MountedModalRecord[] {
  return mountedRecords.filter((r) => !r.unmounted);
}

function openModals(): MountedModalRecord[] {
  return activeRecords().filter((r) => r.open);
}

function createTestRegistry(): MidnightWalletRegistry {
  return new MidnightWalletRegistry([], {
    discover: false,
    includeBuiltins: false,
    storage: null,
  });
}

afterEach(() => {
  activeRoot?.unmount();
  mountedRecords.length = 0;
});

describe("@moonproof/react single modal host ownership", () => {
  test("single <ConnectButton /> opens exactly 1 modal", () => {
    const registry = createTestRegistry();
    const root = new TestRoot();
    root.render(
      reactMock.createElement(
        MoonproofProvider,
        { registry, networkId: "undeployed" },
        reactMock.createElement(ConnectButton, null),
      ),
    );

    expect(activeRecords()).toHaveLength(1);
    expect(openModals()).toHaveLength(0);

    // Simulate clicking the ShadowConnectButton connect trigger.
    act(() => {
      activeRecords()[0]!.onOpenChange(true);
    });
    expect(openModals()).toHaveLength(1);
    expect(openModals()[0]!.kind).toBe("picker");

    act(() => {
      openModals()[0]!.onOpenChange(false);
    });
    expect(openModals()).toHaveLength(0);
  });

  test("<ConnectButton /> + <ConnectModal /> opens ONLY <ConnectModal /> (1 modal total)", () => {
    const registry = createTestRegistry();
    const root = new TestRoot();
    let openFromCtx!: () => void;

    function Probe() {
      const { openConnectModal } = useMoonproof();
      openFromCtx = openConnectModal;
      return null;
    }

    const renderApp = (showExplicitModal: boolean) =>
      reactMock.createElement(
        MoonproofProvider,
        { registry, networkId: "undeployed" },
        reactMock.createElement(Probe, null),
        reactMock.createElement(ConnectButton, null),
        showExplicitModal ? reactMock.createElement(ConnectModal, null) : null,
      );

    root.render(renderApp(true));

    // Click the ConnectButton picker trigger -> ONLY explicit ConnectModal opens.
    const picker = activeRecords().find((r) => r.kind === "picker")!;
    const dialog = activeRecords().find((r) => r.kind === "dialog")!;
    act(() => {
      picker.onOpenChange(true);
    });
    expect(openModals()).toHaveLength(1);
    expect(dialog.open).toBe(true);
    expect(picker.open).toBe(false);

    // Unmounting <ConnectModal /> promotes <ConnectButton /> back to modal host.
    root.render(renderApp(false));
    expect(openModals()).toHaveLength(1);
    expect(picker.open).toBe(true);

    // Re-mounting <ConnectModal /> hands ownership back to <ConnectModal />.
    root.render(renderApp(true));
    expect(openModals()).toHaveLength(1);
    expect(openModals()[0]!.kind).toBe("dialog");
    expect(picker.open).toBe(false);

    // Calling openConnectModal() directly still keeps exactly 1 open modal.
    act(() => openFromCtx());
    expect(openModals()).toHaveLength(1);
  });

  test("two <ConnectButton />s open ONLY 1 modal and promote the second on unmount", () => {
    const registry = createTestRegistry();
    const root = new TestRoot();

    const renderButtons = (showFirst: boolean) =>
      reactMock.createElement(
        MoonproofProvider,
        { registry, networkId: "undeployed" },
        showFirst ? reactMock.createElement(ConnectButton, null) : null,
        reactMock.createElement(ConnectButton, null),
      );

    root.render(renderButtons(true));
    const [first, second] = activeRecords();
    expect(first).toBeDefined();
    expect(second).toBeDefined();

    // Clicking the SECOND button opens ONLY the FIRST button's modal.
    act(() => {
      second!.onOpenChange(true);
    });
    expect(openModals()).toHaveLength(1);
    expect(first!.open).toBe(true);
    expect(second!.open).toBe(false);

    // Unmounting the first button promotes the second to host the open modal.
    root.render(renderButtons(false));
    expect(openModals()).toHaveLength(1);
    expect(second!.open).toBe(true);
  });

  test("render-prop <ConnectButton> deduplicates with sibling <ConnectButton> and <ConnectModal>", () => {
    const registry = createTestRegistry();
    const root = new TestRoot();
    let triggerA!: () => void;
    let triggerB!: () => void;

    const renderWithExplicit = (withModal: boolean) =>
      reactMock.createElement(
        MoonproofProvider,
        { registry, networkId: "undeployed" },
        reactMock.createElement(ConnectButton, {
          children: ({ openConnectModal }: { openConnectModal: () => void }) => {
            triggerA = openConnectModal;
            return reactMock.createElement("button", null);
          },
        }),
        reactMock.createElement(ConnectButton, {
          children: ({ openConnectModal }: { openConnectModal: () => void }) => {
            triggerB = openConnectModal;
            return reactMock.createElement("button", null);
          },
        }),
        withModal ? reactMock.createElement(ConnectModal, null) : null,
      );

    // Without explicit <ConnectModal />, only the first render-prop button mounts a dialog.
    root.render(renderWithExplicit(false));
    expect(activeRecords()).toHaveLength(1);
    act(() => triggerB());
    expect(openModals()).toHaveLength(1);

    // With explicit <ConnectModal />, explicit modal owns the dialog -> still only 1 modal.
    root.render(renderWithExplicit(true));
    expect(activeRecords()).toHaveLength(1);
    expect(openModals()).toHaveLength(1);
    act(() => triggerA());
    expect(openModals()).toHaveLength(1);
  });

  test("controlled <ConnectModal open={...} /> and <ConnectButton connectOpen={...} /> respect explicit props", () => {
    const registry = createTestRegistry();
    const root = new TestRoot();
    let controlledOpen = true;
    let controlledChanges: boolean[] = [];

    const renderControlled = () =>
      reactMock.createElement(
        MoonproofProvider,
        { registry, networkId: "undeployed" },
        reactMock.createElement(ConnectButton, null),
        reactMock.createElement(ConnectModal, {
          open: controlledOpen,
          onOpenChange: (next: boolean) => {
            controlledChanges.push(next);
            controlledOpen = next;
          },
        }),
      );

    root.render(renderControlled());
    const picker = activeRecords().find((r) => r.kind === "picker")!;
    const dialog = activeRecords().find((r) => r.kind === "dialog")!;

    // Controlled ConnectModal obeys open=true while uncontrolled ConnectButton stays closed.
    expect(dialog.open).toBe(true);
    expect(picker.open).toBe(false);

    // Closing the controlled modal calls its onOpenChange handler.
    act(() => {
      dialog.onOpenChange(false);
    });
    expect(controlledChanges).toEqual([false]);
    root.render(renderControlled());
    expect(openModals()).toHaveLength(0);

    // Clicking the uncontrolled ConnectButton still opens ITSELF (controlled modal did not steal ownership).
    act(() => {
      picker.onOpenChange(true);
    });
    expect(openModals()).toHaveLength(1);
    expect(picker.open).toBe(true);
    expect(dialog.open).toBe(false);
  });
});
