import { For, JSX } from "solid-js";
import { getCurrentWindow } from "@tauri-apps/api/window";
import {
  GlobeIcon,
  MinusIcon,
  MousePointer2Icon,
  PanelLeftIcon,
  PencilIcon,
  SquareIcon,
  StickyNoteIcon,
  TerminalIcon,
  TypeIcon,
  XIcon,
} from "lucide-solid";

type Tool = {
  id: string;
  title: string;
  icon: () => JSX.Element;
  ready: boolean;
  onPick?: (anchor: DOMRect) => void;
};

type TitlebarProps = {
  sidebarOpen: boolean;
  onToggleSidebar: () => void;
  onTerminalTool: (anchor: DOMRect) => void;
  onNoteTool: () => void;
};

const appWindow = () => getCurrentWindow();

export function Titlebar(props: TitlebarProps) {
  const tools: Tool[] = [
    { id: "select", title: "select", icon: () => <MousePointer2Icon size={16} />, ready: true },
    {
      id: "terminal",
      title: "add terminal",
      icon: () => <TerminalIcon size={16} />,
      ready: true,
      onPick: (anchor) => props.onTerminalTool(anchor),
    },
    {
      id: "note",
      title: "add note",
      icon: () => <StickyNoteIcon size={16} />,
      ready: true,
      onPick: () => props.onNoteTool(),
    },
    { id: "portal", title: "browser portal (soon)", icon: () => <GlobeIcon size={16} />, ready: false },
    { id: "text", title: "text (soon)", icon: () => <TypeIcon size={16} />, ready: false },
    { id: "draw", title: "draw (soon)", icon: () => <PencilIcon size={16} />, ready: false },
  ];

  return (
    <header class="titlebar" data-tauri-drag-region>
      <div class="titlebar-side" data-tauri-drag-region>
        <button
          class="icon-button"
          classList={{ active: props.sidebarOpen }}
          title="toggle sidebar"
          onClick={props.onToggleSidebar}
        >
          <PanelLeftIcon size={16} />
        </button>
        <span class="wordmark" data-tauri-drag-region>
          fugue
        </span>
      </div>

      <nav class="palette">
        <For each={tools}>
          {(tool) => (
            <button
              class="palette-button"
              classList={{ active: tool.id === "select" }}
              title={tool.title}
              disabled={!tool.ready}
              onClick={(e) => tool.onPick?.(e.currentTarget.getBoundingClientRect())}
            >
              {tool.icon()}
            </button>
          )}
        </For>
      </nav>

      <div class="titlebar-side right" data-tauri-drag-region>
        <button class="window-button" title="minimize" onClick={() => appWindow().minimize()}>
          <MinusIcon size={14} />
        </button>
        <button class="window-button" title="maximize" onClick={() => appWindow().toggleMaximize()}>
          <SquareIcon size={12} />
        </button>
        <button class="window-button close" title="close" onClick={() => appWindow().close()}>
          <XIcon size={14} />
        </button>
      </div>
    </header>
  );
}
