import { For, Show, createMemo, createSignal } from "solid-js";
import { FolderIcon, LockIcon, PlusIcon, SearchIcon } from "lucide-solid";
import { Hello, NoteInfo, TerminalInfo } from "./daemon";

type SidebarProps = {
  terminals: TerminalInfo[];
  notes: NoteInfo[];
  hello: Hello | null;
  socket: string;
  problem: string | null;
  cwd: string;
  onCwdChange: (cwd: string) => void;
  onLocate: (id: string) => void;
};

function describeCommand(info: TerminalInfo) {
  return info.command.length ? info.command.join(" ") : "shell";
}

export function Sidebar(props: SidebarProps) {
  const [filter, setFilter] = createSignal("");

  const visible = createMemo(() => {
    const needle = filter().trim().toLowerCase();
    if (!needle) return props.terminals;
    return props.terminals.filter((t) => `${t.name} ${describeCommand(t)}`.toLowerCase().includes(needle));
  });

  const visibleNotes = createMemo(() => {
    const needle = filter().trim().toLowerCase();
    if (!needle) return props.notes;
    return props.notes.filter((n) => `${n.name} ${n.stack ?? ""}`.toLowerCase().includes(needle));
  });

  return (
    <aside class="sidebar">
      <div class="sidebar-search">
        <label class="search-field">
          <SearchIcon size={14} />
          <input
            placeholder="filter"
            value={filter()}
            onInput={(e) => setFilter(e.currentTarget.value)}
            spellcheck={false}
          />
        </label>
        <button class="icon-button" title="new workspace (soon)" disabled>
          <PlusIcon size={16} />
        </button>
      </div>

      <section class="sidebar-section">
        <h6>workspaces</h6>
        <div class="sidebar-row active">
          <FolderIcon size={14} />
          <span class="row-label">default</span>
          <span class="row-count">{props.terminals.length + props.notes.length}</span>
        </div>
      </section>

      <section class="sidebar-section grow">
        <h6>terminals</h6>
        <For each={visible()} fallback={<p class="sidebar-empty">{filter() ? "no matches" : "no terminals yet"}</p>}>
          {(terminal) => (
            <button class="sidebar-row" title="show on canvas" onClick={() => props.onLocate(terminal.id)}>
              <span class="status-dot" classList={{ live: terminal.status.state === "running" }} />
              <span class="row-label">{terminal.name}</span>
              {terminal.is_conductor && <span class="conductor-badge">conductor</span>}
              <span class="row-detail">{describeCommand(terminal)}</span>
            </button>
          )}
        </For>

        <h6 class="sidebar-subheading">notes</h6>
        <For each={visibleNotes()} fallback={<p class="sidebar-empty">{filter() ? "no matches" : "no notes yet"}</p>}>
          {(note) => (
            <button class="sidebar-row" title="show on canvas" onClick={() => props.onLocate(note.stack_id ?? note.id)}>
              <span class={`note-dot note-dot-${note.color}`} />
              <span class="row-label">{note.name}</span>
              {note.locked && <LockIcon size={11} class="row-lock" />}
              <Show when={note.stack}>{(stack) => <span class="row-detail">{stack()}</span>}</Show>
            </button>
          )}
        </For>
      </section>

      <section class="sidebar-section">
        <h6>new terminals start in</h6>
        <input
          class="sidebar-input"
          placeholder="~"
          value={props.cwd}
          onInput={(e) => props.onCwdChange(e.currentTarget.value)}
          spellcheck={false}
        />
      </section>

      <footer class="sidebar-footer" title={props.socket}>
        <span class="status-dot" classList={{ live: !!props.hello && !props.problem }} />
        <Show when={props.hello} fallback={<span>connecting to fugued…</span>}>
          {(hello) => (
            <span>
              fugued {hello().daemon_version} · v{hello().protocol_version}
            </span>
          )}
        </Show>
        <Show when={props.problem}>
          {(problem) => (
            <span class="problem" title={problem()}>
              {problem()}
            </span>
          )}
        </Show>
      </footer>
    </aside>
  );
}
