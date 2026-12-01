import { For, Show, createSignal, onCleanup, onMount } from "solid-js";
import { createStore, produce, reconcile } from "solid-js/store";
import { Canvas } from "./canvas";
import { TerminalNode } from "./terminal-node";
import { Hello, TerminalInfo, daemon } from "./daemon";
import { Frame, loadFrames, loadViewport, placeNewFrame, saveFrames, saveViewport } from "./layout";
import { pickName } from "./names";

const POLL_INTERVAL_MS = 1500;
const CWD_KEY = "fugue.cwd.v1";

const PRESETS: { label: string; command: string[] }[] = [
  { label: "shell", command: [] },
  { label: "claude", command: ["claude"] },
  { label: "codex", command: ["codex"] },
];

function splitCommand(text: string): string[] {
  return text.trim().split(/\s+/).filter(Boolean);
}

export function App() {
  const [terminals, setTerminals] = createStore<Record<string, TerminalInfo>>({});
  const [order, setOrder] = createSignal<string[]>([]);
  const [frames, setFrames] = createStore<Record<string, Frame>>(loadFrames());
  const [viewport, setViewport] = createSignal(loadViewport());
  const [stack, setStack] = createSignal<string[]>([]);
  const [hello, setHello] = createSignal<Hello | null>(null);
  const [socket, setSocket] = createSignal("");
  const [problem, setProblem] = createSignal<string | null>(null);
  const [custom, setCustom] = createSignal("");
  const [cwd, setCwd] = createSignal(localStorage.getItem(CWD_KEY) ?? "");

  const changeViewport = (next: ReturnType<typeof viewport>) => {
    const snapped = { x: Math.round(next.x), y: Math.round(next.y), zoom: next.zoom };
    setViewport(snapped);
    saveViewport(snapped);
  };

  const changeFrame = (id: string, frame: Frame) => {
    setFrames(id, frame);
    saveFrames({ ...frames });
  };

  const ensureFrame = (id: string, index: number) => {
    if (frames[id]) return;
    setFrames(id, placeNewFrame(viewport(), { width: window.innerWidth, height: window.innerHeight }, index));
  };

  const syncTerminals = async () => {
    try {
      const list = await daemon.list();
      const ids = list.map((t) => t.id);
      setTerminals(reconcile(Object.fromEntries(list.map((t) => [t.id, t]))));
      ids.forEach((id, index) => ensureFrame(id, index));
      setOrder((current) => {
        const kept = current.filter((id) => ids.includes(id));
        return [...kept, ...ids.filter((id) => !kept.includes(id))];
      });
      setFrames(produce((all) => Object.keys(all).forEach((id) => ids.includes(id) || delete all[id])));
      saveFrames({ ...frames });
      setProblem(null);
    } catch (e) {
      setProblem(String(e));
    }
  };

  const spawn = async (command: string[]) => {
    const name = pickName(Object.values(terminals).map((t) => t.name));
    const folder = cwd().trim();
    localStorage.setItem(CWD_KEY, folder);
    try {
      const info = await daemon.spawn(name, command, folder || null, { rows: 24, cols: 80 });
      ensureFrame(info.id, order().length);
      setTerminals(info.id, info);
      setOrder((current) => [...current, info.id]);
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
    saveFrames({ ...frames });
  };

  const bringToFront = (id: string) => {
    if (stack().at(-1) === id) return;
    setStack((current) => [...current.filter((t) => t !== id), id]);
  };

  onMount(() => {
    const timer = setInterval(syncTerminals, POLL_INTERVAL_MS);
    onCleanup(() => clearInterval(timer));
    connect();
  });

  const connect = async () => {
    try {
      setHello(await daemon.hello());
      setSocket(await daemon.socket());
    } catch (e) {
      setProblem(String(e));
    }
    await syncTerminals();
  };

  return (
    <div class="app">
      <main class="stage">
        <Canvas viewport={viewport()} onViewportChange={changeViewport}>
          <For each={order()}>
            {(id) => (
              <Show when={terminals[id] && frames[id]}>
                <TerminalNode
                  info={terminals[id]}
                  frame={frames[id]}
                  zoom={viewport().zoom}
                  layer={stack().indexOf(id) + 1}
                  onFrameChange={(frame) => changeFrame(id, frame)}
                  onClose={() => close(id)}
                  onFocus={() => bringToFront(id)}
                />
              </Show>
            )}
          </For>
        </Canvas>

        <div class="toolbar">
          <span class="brand">fugue</span>
          <For each={PRESETS}>
            {(preset) => (
              <button class="chip" onClick={() => spawn(preset.command)}>
                + {preset.label}
              </button>
            )}
          </For>
          <form
            class="custom"
            onSubmit={(e) => {
              e.preventDefault();
              const command = splitCommand(custom());
              if (command.length) spawn(command).then(() => setCustom(""));
            }}
          >
            <input
              placeholder="command…"
              value={custom()}
              onInput={(e) => setCustom(e.currentTarget.value)}
              spellcheck={false}
            />
          </form>
          <input
            class="cwd"
            placeholder="folder (default: ~)"
            title="working directory for new terminals"
            value={cwd()}
            onInput={(e) => setCwd(e.currentTarget.value)}
            spellcheck={false}
          />
        </div>

        <Show when={order().length === 0 && !problem()}>
          <div class="empty">
            <p>an empty score.</p>
            <p class="hint">
              add a voice from the toolbar, or run <code>fugue spawn Name -- cmd</code> in any terminal.
            </p>
          </div>
        </Show>
      </main>

      <footer class="statusbar">
        <Show when={hello()} fallback={<span class="muted">connecting to fugued…</span>}>
          {(h) => (
            <span>
              fugued {h().daemon_version} · protocol v{h().protocol_version}
              <span class="muted socket"> · {socket()}</span>
            </span>
          )}
        </Show>
        <Show when={problem()}>{(p) => <span class="problem">{p()}</span>}</Show>
        <span class="spacer" />
        <span class="muted">
          {order().length} terminal{order().length === 1 ? "" : "s"}
        </span>
        <button class="chip" onClick={() => changeViewport({ ...viewport(), zoom: 1 })}>
          {Math.round(viewport().zoom * 100)}%
        </button>
        <button class="chip" onClick={() => changeViewport({ x: 80, y: 80, zoom: 1 })}>
          reset view
        </button>
      </footer>
    </div>
  );
}
