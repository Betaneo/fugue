import { For, JSX, Show, createSignal, onCleanup, onMount } from "solid-js";
import { createStore, produce, reconcile } from "solid-js/store";
import {
  BotIcon,
  CodeIcon,
  IdCardIcon,
  LinkIcon,
  LocateIcon,
  ScanIcon,
  SparklesIcon,
  StickyNoteIcon,
  TerminalIcon,
  Trash2Icon,
  UnlinkIcon,
} from "lucide-solid";
import { Canvas } from "./canvas";
import { ConnectionsLayer } from "./connections-layer";
import { CommandPrompt } from "./command-prompt";
import { Connection, Hello, RoleInfo, TerminalInfo, daemon } from "./daemon";
import {
  DEFAULT_FRAME_SIZE,
  Frame,
  Viewport,
  clampZoom,
  loadFrames,
  loadViewport,
  placeNewFrame,
  saveFrames,
  saveViewport,
} from "./layout";
import { ContextMenu, MenuEntry, OpenMenu } from "./menu";
import { pickName } from "./names";
import { Sidebar } from "./sidebar";
import { TerminalNode } from "./terminal-node";
import { Titlebar } from "./titlebar";
import { ZoomControls } from "./zoom-controls";

const POLL_INTERVAL_MS = 1500;
const CWD_KEY = "fugue.cwd.v1";
const SIDEBAR_KEY = "fugue.sidebar.v1";
const FIT_PADDING = 48;

type Point = { x: number; y: number };

const PRESETS: { label: string; command: string[]; icon: () => JSX.Element }[] = [
  { label: "shell", command: [], icon: () => <TerminalIcon size={14} /> },
  { label: "claude code", command: ["claude"], icon: () => <BotIcon size={14} /> },
  { label: "codex", command: ["codex"], icon: () => <CodeIcon size={14} /> },
];

function readSetting(key: string, fallback: string) {
  try {
    return localStorage.getItem(key) ?? fallback;
  } catch {
    return fallback;
  }
}

function writeSetting(key: string, value: string) {
  try {
    localStorage.setItem(key, value);
  } catch {
    return;
  }
}

export function App() {
  let stage!: HTMLElement;

  const [terminals, setTerminals] = createStore<Record<string, TerminalInfo>>({});
  const [order, setOrder] = createSignal<string[]>([]);
  const [stack, setStack] = createSignal<string[]>([]);
  const [connections, setConnections] = createSignal<Connection[]>([]);
  const [roles, setRoles] = createSignal<RoleInfo[]>([]);
  const [session, setSession] = createSignal(0);
  const [frames, setFrames] = createStore<Record<string, Frame>>(loadFrames());
  const [viewport, setViewport] = createSignal(loadViewport());
  const [hello, setHello] = createSignal<Hello | null>(null);
  const [socket, setSocket] = createSignal("");
  const [problem, setProblem] = createSignal<string | null>(null);
  const [cwd, setCwd] = createSignal(readSetting(CWD_KEY, ""));
  const [sidebarOpen, setSidebarOpen] = createSignal(readSetting(SIDEBAR_KEY, "open") === "open");
  const [menu, setMenu] = createSignal<OpenMenu | null>(null);
  const [promptAt, setPromptAt] = createSignal<Point | null>(null);

  const stageSize = () => ({
    width: stage?.clientWidth ?? window.innerWidth,
    height: stage?.clientHeight ?? window.innerHeight,
  });

  const changeViewport = (next: Viewport) => {
    const snapped = { x: Math.round(next.x), y: Math.round(next.y), zoom: clampZoom(next.zoom) };
    setViewport(snapped);
    saveViewport(snapped);
  };

  const zoomAroundCenter = (nextZoom: number) => {
    const { x, y, zoom } = viewport();
    const { width, height } = stageSize();
    const zoomed = clampZoom(nextZoom);
    changeViewport({
      zoom: zoomed,
      x: width / 2 - ((width / 2 - x) * zoomed) / zoom,
      y: height / 2 - ((height / 2 - y) * zoomed) / zoom,
    });
  };

  const toWorld = (clientX: number, clientY: number): Point => {
    const rect = stage.getBoundingClientRect();
    const { x, y, zoom } = viewport();
    return { x: (clientX - rect.left - x) / zoom, y: (clientY - rect.top - y) / zoom };
  };

  const stageCenterInWorld = (): Point => {
    const { x, y, zoom } = viewport();
    const { width, height } = stageSize();
    return {
      x: (width / 2 - x) / zoom - DEFAULT_FRAME_SIZE.width / 2,
      y: (height / 2 - y) / zoom - DEFAULT_FRAME_SIZE.height / 2,
    };
  };

  const persistFrames = () => saveFrames({ ...frames });

  const ensureFrame = (id: string, index: number, at?: Point) => {
    if (frames[id]) return;
    const frame = at
      ? { x: Math.round(at.x), y: Math.round(at.y), ...DEFAULT_FRAME_SIZE }
      : placeNewFrame(viewport(), stageSize(), index);
    setFrames(id, frame);
  };

  const bringToFront = (id: string) => {
    if (stack().at(-1) === id) return;
    setStack((current) => [...current.filter((t) => t !== id), id]);
  };

  const syncTerminals = async () => {
    try {
      const current = await daemon.session();
      if (current !== session()) setSession(current);
      const [list, links, roleList] = await Promise.all([daemon.list(), daemon.connections(), daemon.roles()]);
      setConnections(links);
      setRoles(roleList);
      const ids = list.map((t) => t.id);
      setTerminals(reconcile(Object.fromEntries(list.map((t) => [t.id, t]))));
      ids.forEach((id, index) => ensureFrame(id, index));
      setOrder((current) => {
        const kept = current.filter((id) => ids.includes(id));
        return [...kept, ...ids.filter((id) => !kept.includes(id))];
      });
      setFrames(produce((all) => Object.keys(all).forEach((id) => ids.includes(id) || delete all[id])));
      persistFrames();
      setProblem(null);
    } catch (e) {
      setProblem(String(e));
    }
  };

  const spawn = async (command: string[], at?: Point) => {
    const name = pickName(Object.values(terminals).map((t) => t.name));
    const folder = cwd().trim();
    try {
      const info = await daemon.spawn(name, command, folder || null, { rows: 24, cols: 80 });
      ensureFrame(info.id, order().length, at);
      persistFrames();
      setTerminals(info.id, info);
      setOrder((current) => (current.includes(info.id) ? current : [...current, info.id]));
      bringToFront(info.id);
      setProblem(null);
    } catch (e) {
      setProblem(String(e));
    }
  };

  const close = async (id: string) => {
    try {
      await daemon.kill(id);
    } catch (e) {
      setProblem(String(e));
    }
    setOrder((current) => current.filter((t) => t !== id));
    setStack((current) => current.filter((t) => t !== id));
    setTerminals(produce((all) => delete all[id]));
    setFrames(produce((all) => delete all[id]));
    persistFrames();
  };

  const locate = (id: string) => {
    const frame = frames[id];
    if (!frame) return;
    const { width, height } = stageSize();
    const zoom = viewport().zoom;
    changeViewport({
      zoom,
      x: width / 2 - (frame.x + frame.width / 2) * zoom,
      y: height / 2 - (frame.y + frame.height / 2) * zoom,
    });
    bringToFront(id);
  };

  const fitAll = () => {
    const all = Object.values(frames);
    if (!all.length) {
      changeViewport({ x: 80, y: 80, zoom: 1 });
      return;
    }
    const left = Math.min(...all.map((f) => f.x));
    const top = Math.min(...all.map((f) => f.y));
    const right = Math.max(...all.map((f) => f.x + f.width));
    const bottom = Math.max(...all.map((f) => f.y + f.height));
    const { width, height } = stageSize();
    const zoom = clampZoom(
      Math.min(1, (width - FIT_PADDING * 2) / (right - left), (height - FIT_PADDING * 2) / (bottom - top)),
    );
    changeViewport({
      zoom,
      x: (width - (right - left) * zoom) / 2 - left * zoom,
      y: (height - (bottom - top) * zoom) / 2 - top * zoom,
    });
  };

  const terminalEntries = (at?: Point): MenuEntry[] => [
    ...PRESETS.map((preset) => ({
      label: preset.label,
      icon: preset.icon,
      action: () => spawn(preset.command, at),
    })),
    "separator",
    { label: "custom command…", action: () => setPromptAt(at ?? stageCenterInWorld()) },
  ];

  const openCanvasMenu = (event: MouseEvent) => {
    const at = toWorld(event.clientX, event.clientY);
    setMenu({
      x: event.clientX,
      y: event.clientY,
      entries: [
        {
          label: "add",
          items: [
            { label: "terminal", icon: () => <TerminalIcon size={14} />, items: terminalEntries(at) },
            { label: "note", icon: () => <StickyNoteIcon size={14} />, hint: "soon", disabled: true },
          ],
        },
        "separator",
        { label: "fit everything", icon: () => <ScanIcon size={14} />, action: fitAll },
        { label: "reset zoom", hint: "100%", action: () => zoomAroundCenter(1) },
      ],
    });
  };

  const neighbours = (id: string) =>
    new Set(
      connections()
        .filter((c) => c.a === id || c.b === id)
        .map((c) => (c.a === id ? c.b : c.a)),
    );

  const runAndSync = async (work: () => Promise<unknown>) => {
    try {
      await work();
      setProblem(null);
    } catch (e) {
      setProblem(String(e));
    }
    await syncTerminals();
  };

  const openNodeMenu = (id: string, event: MouseEvent) => {
    const info = terminals[id];
    if (!info) return;
    const linked = neighbours(id);
    const others = order()
      .filter((other) => other !== id && terminals[other])
      .map((other) => terminals[other]);
    const connectable = others.filter((t) => !linked.has(t.id));
    const connected = others.filter((t) => linked.has(t.id));
    setMenu({
      x: event.clientX,
      y: event.clientY,
      entries: [
        { label: "center on canvas", icon: () => <LocateIcon size={14} />, action: () => locate(id) },
        {
          label: info.is_conductor ? "demote conductor" : "promote to conductor",
          icon: () => <SparklesIcon size={14} />,
          action: () => runAndSync(() => daemon.setConductor(id, !info.is_conductor)),
        },
        {
          label: "role",
          icon: () => <IdCardIcon size={14} />,
          hint: info.role ?? undefined,
          items: [
            ...roles().map((role) => ({
              label: role.name,
              disabled: role.name === info.role,
              action: () => runAndSync(() => daemon.assignRole(id, role.name)),
            })),
            ...(roles().length ? (["separator"] as const) : []),
            {
              label: roles().length ? "no role" : "no roles yet — create one with `fugue role create`",
              disabled: !info.role,
              action: () => runAndSync(() => daemon.assignRole(id, null)),
            },
          ],
        },
        {
          label: "connect to",
          icon: () => <LinkIcon size={14} />,
          disabled: connectable.length === 0,
          items: connectable.map((t) => ({ label: t.name, action: () => runAndSync(() => daemon.connect(id, t.id)) })),
        },
        {
          label: "disconnect from",
          icon: () => <UnlinkIcon size={14} />,
          disabled: connected.length === 0,
          items: connected.map((t) => ({ label: t.name, action: () => runAndSync(() => daemon.disconnect(id, t.id)) })),
        },
        { label: "copy name", action: () => navigator.clipboard?.writeText(info.name) },
        "separator",
        {
          label: info.status.state === "running" ? "kill terminal" : "remove",
          icon: () => <Trash2Icon size={14} />,
          danger: true,
          action: () => close(id),
        },
      ],
    });
  };

  const openTerminalTool = (anchor: DOMRect) =>
    setMenu({ x: anchor.left, y: anchor.bottom + 6, entries: terminalEntries() });

  const blockNativeMenu = (event: MouseEvent) => {
    const target = event.target as HTMLElement;
    if (target.closest("input, textarea:not(.xterm-helper-textarea)")) return;
    event.preventDefault();
  };

  const connect = async () => {
    try {
      setHello(await daemon.hello());
      setSocket(await daemon.socket());
    } catch (e) {
      setProblem(String(e));
    }
    await syncTerminals();
  };

  onMount(() => {
    document.addEventListener("contextmenu", blockNativeMenu);
    const timer = setInterval(syncTerminals, POLL_INTERVAL_MS);
    onCleanup(() => {
      clearInterval(timer);
      document.removeEventListener("contextmenu", blockNativeMenu);
    });
    connect();
  });

  return (
    <div class="app">
      <Titlebar
        sidebarOpen={sidebarOpen()}
        onToggleSidebar={() => {
          const next = !sidebarOpen();
          setSidebarOpen(next);
          writeSetting(SIDEBAR_KEY, next ? "open" : "closed");
        }}
        onTerminalTool={openTerminalTool}
      />

      <div class="workspace">
        <Show when={sidebarOpen()}>
          <Sidebar
            terminals={order()
              .map((id) => terminals[id])
              .filter(Boolean)}
            hello={hello()}
            socket={socket()}
            problem={problem()}
            cwd={cwd()}
            onCwdChange={(value) => {
              setCwd(value);
              writeSetting(CWD_KEY, value);
            }}
            onLocate={locate}
          />
        </Show>

        <main
          ref={stage}
          class="stage"
          onContextMenu={(e) => {
            e.preventDefault();
            if (!(e.target as HTMLElement).closest(".node, .zoom-controls")) openCanvasMenu(e);
          }}
        >
          <Canvas viewport={viewport()} onViewportChange={changeViewport}>
            <ConnectionsLayer connections={connections()} frames={frames} />
            <For each={[session()]}>
              {() => (
                <For each={order()}>
                  {(id) => (
                    <Show when={terminals[id] && frames[id]}>
                      <TerminalNode
                        info={terminals[id]}
                        frame={frames[id]}
                        zoom={viewport().zoom}
                        layer={stack().indexOf(id) + 1}
                        onFrameChange={(frame) => {
                          setFrames(id, frame);
                          persistFrames();
                        }}
                        onClose={() => close(id)}
                        onFocus={() => bringToFront(id)}
                        onHeaderMenu={(event) => openNodeMenu(id, event)}
                      />
                    </Show>
                  )}
                </For>
              )}
            </For>
          </Canvas>

          <Show when={order().length === 0}>
            <div class="empty">
              <p>an empty score.</p>
              <p class="hint">
                right-click the canvas to add a voice, or run <code>fugue spawn Name -- cmd</code> in any terminal.
              </p>
            </div>
          </Show>

          <ZoomControls
            zoom={viewport().zoom}
            onZoomBy={(factor) => zoomAroundCenter(viewport().zoom * factor)}
            onReset={() => zoomAroundCenter(1)}
            onFit={fitAll}
          />
        </main>
      </div>

      <Show when={menu()}>{(open) => <ContextMenu menu={open()} onClose={() => setMenu(null)} />}</Show>

      <Show when={promptAt()}>
        {(at) => (
          <CommandPrompt
            onCancel={() => setPromptAt(null)}
            onSubmit={(command) => {
              setPromptAt(null);
              spawn(command, at());
            }}
          />
        )}
      </Show>
    </div>
  );
}
