import { createSignal, onCleanup, onMount } from "solid-js";
import { Terminal } from "@xterm/xterm";
import { FitAddon } from "@xterm/addon-fit";
import "@xterm/xterm/css/xterm.css";
import { TerminalEvent, TerminalInfo, daemon, decodeBase64 } from "./daemon";
import { Frame, MIN_FRAME_SIZE } from "./layout";

type TerminalNodeProps = {
  info: TerminalInfo;
  frame: Frame;
  zoom: number;
  layer: number;
  onFrameChange: (frame: Frame) => void;
  onClose: () => void;
  onFocus: () => void;
  onHeaderMenu: (event: MouseEvent) => void;
};

const THEME = {
  background: "#101217",
  foreground: "#d7dae0",
  cursor: "#8b9cff",
  selectionBackground: "#8b9cff44",
  black: "#1b1e26",
  brightBlack: "#5c6370",
};

function describeCommand(info: TerminalInfo) {
  return info.command.length ? info.command.join(" ") : "shell";
}

export function TerminalNode(props: TerminalNodeProps) {
  let body!: HTMLDivElement;
  const [running, setRunning] = createSignal(props.info.status.state === "running");
  const [error, setError] = createSignal<string | null>(null);

  const dragWith = (event: PointerEvent, apply: (dx: number, dy: number, start: Frame) => Frame) => {
    if (event.button !== 0) return;
    event.preventDefault();
    event.stopPropagation();
    const target = event.currentTarget as HTMLElement;
    target.setPointerCapture(event.pointerId);
    const start = { ...props.frame };
    const origin = { x: event.clientX, y: event.clientY };
    const move = (e: PointerEvent) =>
      props.onFrameChange(apply((e.clientX - origin.x) / props.zoom, (e.clientY - origin.y) / props.zoom, start));
    const stop = () => {
      target.removeEventListener("pointermove", move);
      target.removeEventListener("pointerup", stop);
      target.removeEventListener("pointercancel", stop);
    };
    target.addEventListener("pointermove", move);
    target.addEventListener("pointerup", stop);
    target.addEventListener("pointercancel", stop);
  };

  const startMove = (event: PointerEvent) => {
    if ((event.target as HTMLElement).closest("button")) return;
    props.onFocus();
    dragWith(event, (dx, dy, start) => ({ ...start, x: Math.round(start.x + dx), y: Math.round(start.y + dy) }));
  };

  const startResize = (event: PointerEvent) =>
    dragWith(event, (dx, dy, start) => ({
      ...start,
      width: Math.round(Math.max(MIN_FRAME_SIZE.width, start.width + dx)),
      height: Math.round(Math.max(MIN_FRAME_SIZE.height, start.height + dy)),
    }));

  onMount(() => {
    const term = new Terminal({
      fontFamily: '"JetBrains Mono", "Fira Code", ui-monospace, monospace',
      fontSize: 13,
      lineHeight: 1.15,
      cursorBlink: true,
      scrollback: 5000,
      allowProposedApi: true,
      theme: THEME,
    });
    const fit = new FitAddon();
    term.loadAddon(fit);
    term.open(body);

    const id = props.info.id;
    let ready = false;
    const queued: TerminalEvent[] = [];
    const apply = (event: TerminalEvent) => {
      if (event.event === "output") {
        term.write(decodeBase64(event.data));
      } else if (event.event === "replaced") {
        ready = false;
        term.reset();
        lastSize = { rows: 0, cols: 0 };
        attach();
      } else {
        setRunning(false);
        term.write(`\r\n\x1b[2m[process exited${event.code === null ? "" : ` with ${event.code}`}]\x1b[0m\r\n`);
      }
    };
    const onEvent = (event: TerminalEvent) => (ready ? apply(event) : queued.push(event));

    let lastSize = { rows: 0, cols: 0 };
    const syncSize = () => {
      if (!body.isConnected || body.clientWidth === 0) return;
      fit.fit();
      if (term.rows === lastSize.rows && term.cols === lastSize.cols) return;
      lastSize = { rows: term.rows, cols: term.cols };
      if (running()) daemon.resize(id, lastSize).catch(() => undefined);
    };

    let frame = 0;
    const observer = new ResizeObserver(() => {
      cancelAnimationFrame(frame);
      frame = requestAnimationFrame(syncSize);
    });

    const attach = async () => {
      syncSize();
      try {
        const attached = await daemon.attach(id, onEvent);
        term.write(decodeBase64(attached.snapshot));
        queued.splice(0).forEach(apply);
        ready = true;
        setRunning(attached.info.status.state === "running");
        observer.observe(body);
      } catch (e) {
        setError(String(e));
      }
    };
    attach();

    const input = term.onData((data) => daemon.sendText(id, data).catch(() => undefined));
    const binary = term.onBinary((data) => daemon.sendBinary(id, data).catch(() => undefined));
    const keepWheel = (event: WheelEvent) => {
      if (!event.ctrlKey && !event.metaKey) event.stopPropagation();
    };
    body.addEventListener("wheel", keepWheel);

    onCleanup(() => {
      cancelAnimationFrame(frame);
      observer.disconnect();
      body.removeEventListener("wheel", keepWheel);
      input.dispose();
      binary.dispose();
      daemon.detach(id).catch(() => undefined);
      term.dispose();
    });
  });

  return (
    <div
      class="node"
      classList={{ exited: !running() }}
      style={{
        transform: `translate(${props.frame.x}px, ${props.frame.y}px)`,
        width: `${props.frame.width}px`,
        height: `${props.frame.height}px`,
        "z-index": props.layer,
      }}
      onPointerDown={(e) => {
        e.stopPropagation();
        props.onFocus();
      }}
    >
      <header
        class="node-header"
        onPointerDown={startMove}
        onContextMenu={(e) => {
          e.preventDefault();
          e.stopPropagation();
          props.onHeaderMenu(e);
        }}
      >
        <span class="status-dot" classList={{ live: running() }} />
        <span class="node-name">{props.info.name}</span>
        {props.info.is_conductor && <span class="conductor-badge">conductor</span>}
        {props.info.role && <span class="role-badge">{props.info.role}</span>}
        <span class="node-command">{describeCommand(props.info)}</span>
        <button class="icon-button" title={running() ? "kill terminal" : "remove"} onClick={props.onClose}>
          ×
        </button>
      </header>
      <div class="node-body" ref={body} />
      {error() && <div class="node-error">{error()}</div>}
      <div class="resize-handle" onPointerDown={startResize} />
    </div>
  );
}
