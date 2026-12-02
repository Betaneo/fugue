import { For, JSX, Show, createSignal, onCleanup, onMount } from "solid-js";
import { createStore, produce, reconcile } from "solid-js/store";
import {
  BotIcon,
  CodeIcon,
  FileTextIcon,
  IdCardIcon,
  LayersIcon,
  LinkIcon,
  LocateIcon,
  LockIcon,
  PaletteIcon,
  PencilIcon,
  PlusIcon,
  ScanIcon,
  SparklesIcon,
  StickyNoteIcon,
  TerminalIcon,
  Trash2Icon,
  UnlinkIcon,
  UnlockIcon,
} from "lucide-solid";
import { Canvas } from "./canvas";
import { ConnectionsLayer } from "./connections-layer";
import { CommandPrompt } from "./command-prompt";
import { Connection, Hello, NOTE_COLORS, NoteInfo, RoleInfo, StackInfo, TerminalInfo, daemon } from "./daemon";
import {
  DEFAULT_FRAME_SIZE,
  DEFAULT_NOTE_SIZE,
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
import { NoteNode } from "./note-node";
import { Sidebar } from "./sidebar";
import { StackNode } from "./stack-node";
import { TerminalNode } from "./terminal-node";
import { TextPrompt, TextPromptConfig } from "./text-prompt";
import { Titlebar } from "./titlebar";
import { ZoomControls } from "./zoom-controls";

const POLL_INTERVAL_MS = 1500;
const CWD_KEY = "fugue.cwd.v1";
const SIDEBAR_KEY = "fugue.sidebar.v1";
const FIT_PADDING = 48;

type Point = { x: number; y: number };
type CanvasTarget = { id: string; label: string; hint?: string };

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
  const [notes, setNotes] = createStore<Record<string, NoteInfo>>({});
  const [noteOrder, setNoteOrder] = createSignal<string[]>([]);
  const [stacks, setStacks] = createSignal<StackInfo[]>([]);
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
  const [textPrompt, setTextPrompt] = createSignal<TextPromptConfig | null>(null);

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

  const stageCenterInWorld = (size = DEFAULT_FRAME_SIZE): Point => {
    const { x, y, zoom } = viewport();
    const { width, height } = stageSize();
    return {
      x: (width / 2 - x) / zoom - size.width / 2,
      y: (height / 2 - y) / zoom - size.height / 2,
    };
  };

  const persistFrames = () => saveFrames({ ...frames });

  const ensureFrame = (id: string, index: number, at?: Point, size = DEFAULT_FRAME_SIZE) => {
    if (frames[id]) return;
    const frame = at
      ? { x: Math.round(at.x), y: Math.round(at.y), ...size }
      : placeNewFrame(viewport(), stageSize(), index, size);
    setFrames(id, frame);
  };

  const bringToFront = (id: string) => {
    if (stack().at(-1) === id) return;
    setStack((current) => [...current.filter((t) => t !== id), id]);
  };

  const unstackedNotes = () => noteOrder().filter((id) => notes[id] && !notes[id].stack_id);

  const syncState = async () => {
    try {
      const current = await daemon.session();
      if (current !== session()) setSession(current);
      const [list, links, roleList, noteList, stackList] = await Promise.all([
        daemon.list(),
        daemon.connections(),
        daemon.roles(),
        daemon.notes(),
        daemon.stacks(),
      ]);
      setConnections(links);
      setRoles(roleList);
      setStacks(stackList);

      const ids = list.map((t) => t.id);
      setTerminals(reconcile(Object.fromEntries(list.map((t) => [t.id, t]))));
      ids.forEach((id, index) => ensureFrame(id, index));
      setOrder((current) => {
        const kept = current.filter((id) => ids.includes(id));
        return [...kept, ...ids.filter((id) => !kept.includes(id))];
      });

      const nIds = noteList.map((n) => n.id);
      setNotes(reconcile(Object.fromEntries(noteList.map((n) => [n.id, n]))));
      setNoteOrder((current) => {
        const kept = current.filter((id) => nIds.includes(id));
        return [...kept, ...nIds.filter((id) => !kept.includes(id))];
      });

      const looseNoteIds = noteList.filter((n) => !n.stack_id).map((n) => n.id);
      const stackIds = stackList.map((s) => s.id);
      looseNoteIds.forEach((id, index) => ensureFrame(id, ids.length + index, undefined, DEFAULT_NOTE_SIZE));
      stackIds.forEach((id, index) =>
        ensureFrame(id, ids.length + looseNoteIds.length + index, undefined, DEFAULT_NOTE_SIZE),
      );

      const activeFrameIds = new Set([...ids, ...looseNoteIds, ...stackIds]);
      setFrames(produce((all) => Object.keys(all).forEach((id) => activeFrameIds.has(id) || delete all[id])));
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

  const createNote = async (at?: Point, targetStack?: string) => {
    try {
      const info = await daemon.noteCreate("", { stack: targetStack });
      const nodeId = info.stack_id ?? info.id;
      ensureFrame(nodeId, order().length + unstackedNotes().length, at, DEFAULT_NOTE_SIZE);
      persistFrames();
      await syncState();
      bringToFront(nodeId);
    } catch (e) {
      setProblem(String(e));
    }
  };

  const openImportPrompt = (at?: Point) => {
    setTextPrompt({
      label: "import a .md or .txt file as a linked note",
      placeholder: "~/path/to/notes.md",
      onSubmit: async (path) => {
        setTextPrompt(null);
        try {
          const info = await daemon.noteImport(path, false);
          ensureFrame(info.id, order().length + unstackedNotes().length, at, DEFAULT_NOTE_SIZE);
          persistFrames();
          await syncState();
          bringToFront(info.id);
        } catch (e) {
          setProblem(String(e));
        }
      },
    });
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

  const deleteNote = async (id: string) => {
    await runAndSync(() => daemon.noteDelete(id));
  };

  const deleteStack = async (id: string) => {
    await runAndSync(() => daemon.noteDeleteStack(id));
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
            { label: "note", icon: () => <StickyNoteIcon size={14} />, action: () => createNote(at) },
            { label: "import note…", icon: () => <FileTextIcon size={14} />, action: () => openImportPrompt(at) },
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

  const canvasTargets = (excludeId: string): CanvasTarget[] => {
    const targets: CanvasTarget[] = [];
    for (const id of order()) {
      const t = terminals[id];
      if (t && id !== excludeId) targets.push({ id, label: t.name });
    }
    for (const id of unstackedNotes()) {
      const n = notes[id];
      if (n && id !== excludeId) targets.push({ id, label: n.name, hint: "note" });
    }
    for (const s of stacks()) {
      if (s.id !== excludeId) targets.push({ id: s.id, label: s.name, hint: "stack" });
    }
    return targets;
  };

  const connectionMenuEntries = (id: string): MenuEntry[] => {
    const linked = neighbours(id);
    const others = canvasTargets(id);
    const connectable = others.filter((t) => !linked.has(t.id));
    const connected = others.filter((t) => linked.has(t.id));
    return [
      {
        label: "connect to",
        icon: () => <LinkIcon size={14} />,
        disabled: connectable.length === 0,
        items: connectable.map((t) => ({
          label: t.label,
          hint: t.hint,
          action: () => runAndSync(() => daemon.connect(id, t.id)),
        })),
      },
      {
        label: "disconnect from",
        icon: () => <UnlinkIcon size={14} />,
        disabled: connected.length === 0,
        items: connected.map((t) => ({
          label: t.label,
          hint: t.hint,
          action: () => runAndSync(() => daemon.disconnect(id, t.id)),
        })),
      },
    ];
  };

  const runAndSync = async (work: () => Promise<unknown>) => {
    try {
      await work();
      setProblem(null);
    } catch (e) {
      setProblem(String(e));
    }
    await syncState();
  };

  const openNodeMenu = (id: string, event: MouseEvent) => {
    const info = terminals[id];
    if (!info) return;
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
        ...connectionMenuEntries(id),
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

  const openNoteMenu = (note: NoteInfo, event: MouseEvent) => {
    const existingStacks = stacks().filter((s) => s.id !== note.stack_id);
    const stackEntries: MenuEntry[] = [
      ...existingStacks.map((s) => ({
        label: s.name,
        action: () => runAndSync(() => daemon.noteStack(note.id, s.name)),
      })),
      ...(existingStacks.length ? (["separator"] as const) : []),
      {
        label: "new stack…",
        icon: () => <PlusIcon size={14} />,
        action: () =>
          setTextPrompt({
            label: `stack "${note.name}" into`,
            placeholder: "stack name",
            initial: note.name,
            onSubmit: (stackName) => {
              setTextPrompt(null);
              runAndSync(() => daemon.noteStack(note.id, stackName));
            },
          }),
      },
    ];

    setMenu({
      x: event.clientX,
      y: event.clientY,
      entries: [
        {
          label: "center on canvas",
          icon: () => <LocateIcon size={14} />,
          action: () => locate(note.stack_id ?? note.id),
        },
        {
          label: "rename…",
          icon: () => <PencilIcon size={14} />,
          disabled: note.locked,
          action: () =>
            setTextPrompt({
              label: "rename note",
              placeholder: note.name,
              initial: note.name,
              onSubmit: (rename) => {
                setTextPrompt(null);
                runAndSync(() => daemon.noteStyle(note.id, { rename }));
              },
            }),
        },
        {
          label: "color",
          icon: () => <PaletteIcon size={14} />,
          hint: note.color,
          items: NOTE_COLORS.map((color) => ({
            label: color,
            disabled: color === note.color,
            action: () => runAndSync(() => daemon.noteStyle(note.id, { color })),
          })),
        },
        {
          label: note.locked ? "unlock" : "lock",
          icon: () => (note.locked ? <UnlockIcon size={14} /> : <LockIcon size={14} />),
          action: () => runAndSync(() => daemon.noteStyle(note.id, { locked: !note.locked })),
        },
        {
          label: "stack into",
          icon: () => <LayersIcon size={14} />,
          disabled: note.locked,
          items: stackEntries,
        },
        ...(note.stack_id
          ? [
              {
                label: "unstack",
                disabled: note.locked,
                action: () => runAndSync(() => daemon.noteUnstack(note.id)),
              } as MenuEntry,
            ]
          : connectionMenuEntries(note.id)),
        { label: "copy name", action: () => navigator.clipboard?.writeText(note.name) },
        "separator",
        {
          label: "delete note",
          icon: () => <Trash2Icon size={14} />,
          danger: true,
          disabled: note.locked,
          action: () => deleteNote(note.id),
        },
      ],
    });
  };

  const openStackMenu = (s: StackInfo, event: MouseEvent, activeNote: NoteInfo | undefined) => {
    setMenu({
      x: event.clientX,
      y: event.clientY,
      entries: [
        { label: "center on canvas", icon: () => <LocateIcon size={14} />, action: () => locate(s.id) },
        {
          label: "add note to stack",
          icon: () => <PlusIcon size={14} />,
          action: () => createNote(undefined, s.name),
        },
        ...(activeNote
          ? [
              {
                label: `unstack "${activeNote.name}"`,
                disabled: activeNote.locked,
                action: () => runAndSync(() => daemon.noteUnstack(activeNote.id)),
              } as MenuEntry,
            ]
          : []),
        ...connectionMenuEntries(s.id),
        { label: "copy stack name", action: () => navigator.clipboard?.writeText(s.name) },
        "separator",
        {
          label: "delete stack",
          icon: () => <Trash2Icon size={14} />,
          danger: true,
          disabled: s.note_ids.some((id) => notes[id]?.locked),
          action: () => deleteStack(s.id),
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
    await syncState();
  };

  onMount(() => {
    document.addEventListener("contextmenu", blockNativeMenu);
    const timer = setInterval(syncState, POLL_INTERVAL_MS);
    onCleanup(() => {
      clearInterval(timer);
      document.removeEventListener("contextmenu", blockNativeMenu);
    });
    connect();
  });

  const isEmpty = () => order().length === 0 && noteOrder().length === 0 && stacks().length === 0;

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
        onNoteTool={() => createNote(stageCenterInWorld(DEFAULT_NOTE_SIZE))}
      />

      <div class="workspace">
        <Show when={sidebarOpen()}>
          <Sidebar
            terminals={order()
              .map((id) => terminals[id])
              .filter(Boolean)}
            notes={noteOrder()
              .map((id) => notes[id])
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

            <For each={unstackedNotes()}>
              {(id) => (
                <Show when={notes[id] && frames[id]}>
                  <NoteNode
                    info={notes[id]}
                    frame={frames[id]}
                    zoom={viewport().zoom}
                    layer={stack().indexOf(id) + 1}
                    onFrameChange={(frame) => {
                      setFrames(id, frame);
                      persistFrames();
                    }}
                    onDelete={() => deleteNote(id)}
                    onFocus={() => bringToFront(id)}
                    onSaved={syncState}
                    onHeaderMenu={(event) => openNoteMenu(notes[id], event)}
                  />
                </Show>
              )}
            </For>

            <For each={stacks()}>
              {(s) => (
                <Show when={frames[s.id]}>
                  <StackNode
                    stack={s}
                    notes={s.note_ids.map((id) => notes[id]).filter(Boolean)}
                    frame={frames[s.id]}
                    zoom={viewport().zoom}
                    layer={stack().indexOf(s.id) + 1}
                    onFrameChange={(frame) => {
                      setFrames(s.id, frame);
                      persistFrames();
                    }}
                    onDelete={() => deleteStack(s.id)}
                    onFocus={() => bringToFront(s.id)}
                    onSaved={syncState}
                    onHeaderMenu={(event, activeNote) => openStackMenu(s, event, activeNote)}
                    onNoteMenu={(note, event) => openNoteMenu(note, event)}
                  />
                </Show>
              )}
            </For>
          </Canvas>

          <Show when={isEmpty()}>
            <div class="empty">
              <p>an empty score.</p>
              <p class="hint">
                right-click the canvas to add a voice or note, or run <code>fugue spawn Name -- cmd</code> in any
                terminal.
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

      <Show when={textPrompt()}>
        {(config) => <TextPrompt config={config()} onCancel={() => setTextPrompt(null)} />}
      </Show>
    </div>
  );
}
