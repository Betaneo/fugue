import { For } from "solid-js";
import { Connection } from "./daemon";
import { Frame } from "./layout";

type ConnectionsLayerProps = {
  connections: Connection[];
  frames: Record<string, Frame>;
};

const MAX_SAG = 140;

function center(frame: Frame) {
  return { x: frame.x + frame.width / 2, y: frame.y + frame.height / 2 };
}

function ropePath(from: Frame, to: Frame) {
  const a = center(from);
  const b = center(to);
  const sag = Math.min(MAX_SAG, Math.hypot(b.x - a.x, b.y - a.y) * 0.25);
  return `M ${a.x} ${a.y} C ${a.x} ${a.y + sag}, ${b.x} ${b.y + sag}, ${b.x} ${b.y}`;
}

export function ConnectionsLayer(props: ConnectionsLayerProps) {
  const visible = () => props.connections.filter((c) => props.frames[c.a] && props.frames[c.b]);

  return (
    <svg class="connections-layer" aria-hidden="true">
      <For each={visible()}>
        {(link) => <path class="rope" d={ropePath(props.frames[link.a], props.frames[link.b])} />}
      </For>
    </svg>
  );
}
