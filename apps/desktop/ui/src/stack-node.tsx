import { For, Show, createEffect, createSignal } from "solid-js";
import { LayersIcon, LockIcon } from "lucide-solid";
import { NoteInfo, StackInfo } from "./daemon";
import { Frame, MIN_NOTE_SIZE } from "./layout";
import { NoteEditor, dragFrame } from "./note-node";

type StackNodeProps = {
  stack: StackInfo;
  notes: NoteInfo[];
  frame: Frame;
  zoom: number;
  layer: number;
  onFrameChange: (frame: Frame) => void;
  onDelete: () => void;
  onFocus: () => void;
  onSaved: () => void;
  onHeaderMenu: (event: MouseEvent, activeNote: NoteInfo | undefined) => void;
  onNoteMenu: (note: NoteInfo, event: MouseEvent) => void;
};

export function StackNode(props: StackNodeProps) {
  const [activeId, setActiveId] = createSignal<string | null>(null);

  createEffect(() => {
    const list = props.notes;
    if (!list.length) {
      setActiveId(null);
      return;
    }
    if (!activeId() || !list.some((n) => n.id === activeId())) {
      setActiveId(list[0].id);
    }
  });

  const activeNote = () => props.notes.find((n) => n.id === activeId()) ?? props.notes[0];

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
      class={`node note-node stack-node note-${activeNote()?.color ?? "gray"}`}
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
          props.onHeaderMenu(e, activeNote());
        }}
      >
        <span class="note-icon">
          <LayersIcon size={13} />
        </span>
        <span class="node-name note-title">{props.stack.name}</span>
        <span class="note-badge">{props.notes.length}</span>
        <button class="icon-button" title="delete stack" onClick={props.onDelete}>
          ×
        </button>
      </header>

      <div class="stack-tabs">
        <For each={props.notes}>
          {(note) => (
            <button
              class="stack-tab"
              classList={{ active: activeNote()?.id === note.id }}
              onClick={() => setActiveId(note.id)}
              onContextMenu={(e) => {
                e.preventDefault();
                e.stopPropagation();
                setActiveId(note.id);
                props.onNoteMenu(note, e);
              }}
            >
              <span class={`note-dot note-dot-${note.color}`} />
              <span>{note.name}</span>
              {note.locked && <LockIcon size={10} />}
            </button>
          )}
        </For>
      </div>

      <Show when={activeNote()}>{(note) => <NoteEditor info={note()} onSaved={props.onSaved} />}</Show>
      <div class="resize-handle" onPointerDown={startResize} />
    </div>
  );
}
