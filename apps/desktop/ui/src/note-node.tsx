import { Show, createEffect, createSignal, onCleanup } from "solid-js";
import { FileTextIcon, LockIcon, StickyNoteIcon } from "lucide-solid";
import { NoteInfo, daemon } from "./daemon";
import { Frame, MIN_NOTE_SIZE } from "./layout";

const SAVE_DELAY_MS = 450;

export function formatEdited(updatedBy: string | null, updatedAt: number): string {
  const who = updatedBy ? `edited by ${updatedBy}` : "edited";
  if (!updatedAt) return who;
  const delta = Math.max(0, Math.floor(Date.now() / 1000) - updatedAt);
  if (delta < 60) return `${who}, just now`;
  if (delta < 3600) return `${who}, ${Math.floor(delta / 60)} min ago`;
  if (delta < 86400) return `${who}, ${Math.floor(delta / 3600)}h ago`;
  return `${who}, ${Math.floor(delta / 86400)}d ago`;
}

export function basename(path: string): string {
  return path.split("/").filter(Boolean).at(-1) ?? path;
}

export function dragFrame(
  event: PointerEvent,
  zoom: number,
  frame: () => Frame,
  onFrameChange: (frame: Frame) => void,
  apply: (dx: number, dy: number, start: Frame) => Frame,
) {
  if (event.button !== 0) return;
  event.preventDefault();
  event.stopPropagation();
  const target = event.currentTarget as HTMLElement;
  target.setPointerCapture(event.pointerId);
  const start = { ...frame() };
  const origin = { x: event.clientX, y: event.clientY };
  const move = (e: PointerEvent) =>
    onFrameChange(apply((e.clientX - origin.x) / zoom, (e.clientY - origin.y) / zoom, start));
  const stop = () => {
    target.removeEventListener("pointermove", move);
    target.removeEventListener("pointerup", stop);
    target.removeEventListener("pointercancel", stop);
  };
  target.addEventListener("pointermove", move);
  target.addEventListener("pointerup", stop);
  target.addEventListener("pointercancel", stop);
}

export function NoteEditor(props: { info: NoteInfo; onSaved: () => void }) {
  const [content, setContent] = createSignal("");
  const [dirty, setDirty] = createSignal(false);
  const [error, setError] = createSignal<string | null>(null);
  let lastLoadedId = "";
  let lastLoadedAt = -1;
  let timer: number | undefined;

  const flush = async (noteId: string, text: string) => {
    clearTimeout(timer);
    timer = undefined;
    try {
      const updated = await daemon.noteWrite(noteId, text);
      lastLoadedId = updated.id;
      lastLoadedAt = updated.updated_at;
      setDirty(false);
      setError(null);
      props.onSaved();
    } catch (e) {
      setError(String(e));
    }
  };

  createEffect(() => {
    const id = props.info.id;
    const updatedAt = props.info.updated_at;
    if (id !== lastLoadedId) {
      clearTimeout(timer);
      timer = undefined;
      setDirty(false);
      lastLoadedId = id;
      lastLoadedAt = updatedAt;
      daemon
        .noteRead(id)
        .then((res) => {
          if (props.info.id === id) {
            setContent(res.content);
            setError(null);
          }
        })
        .catch((e) => setError(String(e)));
      return;
    }
    if (updatedAt !== lastLoadedAt && !dirty()) {
      lastLoadedAt = updatedAt;
      daemon
        .noteRead(id)
        .then((res) => {
          if (props.info.id === id && !dirty()) {
            setContent(res.content);
            setError(null);
          }
        })
        .catch((e) => setError(String(e)));
    }
  });

  onCleanup(() => clearTimeout(timer));

  const handleInput = (value: string) => {
    if (props.info.locked) return;
    setContent(value);
    setDirty(true);
    clearTimeout(timer);
    const id = props.info.id;
    timer = window.setTimeout(() => flush(id, value), SAVE_DELAY_MS);
  };

  const handleBlur = () => {
    if (dirty() && !props.info.locked) flush(props.info.id, content());
  };

  return (
    <>
      <textarea
        class="note-editor"
        placeholder="write markdown…"
        value={content()}
        readOnly={props.info.locked}
        spellcheck={false}
        onInput={(e) => handleInput(e.currentTarget.value)}
        onBlur={handleBlur}
        onWheel={(e) => {
          if (!e.ctrlKey && !e.metaKey) e.stopPropagation();
        }}
      />
      <Show when={error()}>{(msg) => <div class="node-error">{msg()}</div>}</Show>
      <footer class="note-footer">
        <Show when={props.info.linked_file}>
          {(file) => (
            <span class="note-linked" title={file()}>
              <FileTextIcon size={11} />
              {basename(file())}
            </span>
          )}
        </Show>
        <span class="note-meta">
          {dirty() ? "saving…" : formatEdited(props.info.updated_by, props.info.updated_at)}
        </span>
      </footer>
    </>
  );
}

type NoteNodeProps = {
  info: NoteInfo;
  frame: Frame;
  zoom: number;
  layer: number;
  onFrameChange: (frame: Frame) => void;
  onDelete: () => void;
  onFocus: () => void;
  onSaved: () => void;
  onHeaderMenu: (event: MouseEvent) => void;
};

export function NoteNode(props: NoteNodeProps) {
  const startMove = (event: PointerEvent) => {
    if ((event.target as HTMLElement).closest("button")) return;
    props.onFocus();
    dragFrame(
      event,
      props.zoom,
      () => props.frame,
      props.onFrameChange,
      (dx, dy, start) => ({ ...start, x: Math.round(start.x + dx), y: Math.round(start.y + dy) }),
    );
  };

  const startResize = (event: PointerEvent) =>
    dragFrame(
      event,
      props.zoom,
      () => props.frame,
      props.onFrameChange,
      (dx, dy, start) => ({
        ...start,
        width: Math.round(Math.max(MIN_NOTE_SIZE.width, start.width + dx)),
        height: Math.round(Math.max(MIN_NOTE_SIZE.height, start.height + dy)),
      }),
    );

  return (
    <div
      class={`node note-node note-${props.info.color}`}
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
        class="node-header note-header"
        onPointerDown={startMove}
        onContextMenu={(e) => {
          e.preventDefault();
          e.stopPropagation();
          props.onHeaderMenu(e);
        }}
      >
        <span class="note-icon">{props.info.locked ? <LockIcon size={13} /> : <StickyNoteIcon size={13} />}</span>
        <span class="node-name note-title">{props.info.name}</span>
        {props.info.locked && <span class="note-badge">locked</span>}
        <button class="icon-button" title="delete note" onClick={props.onDelete}>
          ×
        </button>
      </header>
      <NoteEditor info={props.info} onSaved={props.onSaved} />
      <div class="resize-handle" onPointerDown={startResize} />
    </div>
  );
}
