import { For, JSX, Show, createSignal, onCleanup, onMount } from "solid-js";
import { ChevronRightIcon } from "lucide-solid";

export type MenuAction = {
  label: string;
  icon?: () => JSX.Element;
  hint?: string;
  disabled?: boolean;
  danger?: boolean;
  action?: () => void;
  items?: MenuEntry[];
};

export type MenuEntry = MenuAction | "separator";

export type OpenMenu = { x: number; y: number; entries: MenuEntry[] };

const MENU_WIDTH = 220;
const EDGE = 8;

function MenuPanel(props: { entries: MenuEntry[]; onClose: () => void; nested?: boolean }) {
  let panel!: HTMLDivElement;
  const [flipped, setFlipped] = createSignal(false);

  onMount(() => {
    if (props.nested && panel.getBoundingClientRect().right > window.innerWidth - EDGE) setFlipped(true);
  });

  return (
    <div ref={panel} class="menu-panel" classList={{ nested: props.nested, flipped: flipped() }} role="menu">
      <For each={props.entries}>
        {(entry) =>
          entry === "separator" ? (
            <div class="menu-separator" role="separator" />
          ) : (
            <MenuRow entry={entry} onClose={props.onClose} />
          )
        }
      </For>
    </div>
  );
}

function MenuRow(props: { entry: MenuAction; onClose: () => void }) {
  const [open, setOpen] = createSignal(false);
  const hasItems = () => !!props.entry.items?.length;

  const activate = () => {
    if (props.entry.disabled) return;
    if (hasItems()) {
      setOpen(true);
      return;
    }
    props.entry.action?.();
    props.onClose();
  };

  return (
    <div
      class="menu-row"
      classList={{ disabled: props.entry.disabled, danger: props.entry.danger, open: open() }}
      role="menuitem"
      aria-disabled={props.entry.disabled}
      onPointerEnter={() => hasItems() && !props.entry.disabled && setOpen(true)}
      onPointerLeave={() => setOpen(false)}
      onClick={activate}
    >
      <span class="menu-icon">{props.entry.icon?.()}</span>
      <span class="menu-label">{props.entry.label}</span>
      <Show when={props.entry.hint}>
        <span class="menu-hint">{props.entry.hint}</span>
      </Show>
      <Show when={hasItems()}>
        <ChevronRightIcon size={14} class="menu-chevron" />
      </Show>
      <Show when={open() && hasItems()}>
        <MenuPanel entries={props.entry.items!} onClose={props.onClose} nested />
      </Show>
    </div>
  );
}

export function ContextMenu(props: { menu: OpenMenu; onClose: () => void }) {
  let root!: HTMLDivElement;

  const position = () => ({
    left: `${Math.max(EDGE, Math.min(props.menu.x, window.innerWidth - MENU_WIDTH - EDGE))}px`,
    top: `${Math.max(EDGE, Math.min(props.menu.y, window.innerHeight - EDGE - 40))}px`,
  });

  onMount(() => {
    const closeOutside = (event: PointerEvent) => {
      if (!root.contains(event.target as Node)) props.onClose();
    };
    const closeOnEscape = (event: KeyboardEvent) => event.key === "Escape" && props.onClose();
    const close = () => props.onClose();
    document.addEventListener("pointerdown", closeOutside, true);
    document.addEventListener("keydown", closeOnEscape);
    window.addEventListener("blur", close);
    window.addEventListener("resize", close);
    onCleanup(() => {
      document.removeEventListener("pointerdown", closeOutside, true);
      document.removeEventListener("keydown", closeOnEscape);
      window.removeEventListener("blur", close);
      window.removeEventListener("resize", close);
    });
  });

  return (
    <div ref={root} class="context-menu" style={position()} onContextMenu={(e) => e.preventDefault()}>
      <MenuPanel entries={props.menu.entries} onClose={props.onClose} />
    </div>
  );
}
