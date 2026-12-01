import { JSX, onCleanup, onMount } from "solid-js";
import { Viewport, clampZoom } from "./layout";

type CanvasProps = {
  viewport: Viewport;
  onViewportChange: (viewport: Viewport) => void;
  children: JSX.Element;
};

const GRID = 24;
const WHEEL_ZOOM_SPEED = 0.0015;

export function Canvas(props: CanvasProps) {
  let surface!: HTMLDivElement;

  const zoomAround = (clientX: number, clientY: number, nextZoom: number) => {
    const { x, y, zoom } = props.viewport;
    const rect = surface.getBoundingClientRect();
    const px = clientX - rect.left;
    const py = clientY - rect.top;
    const zoomed = clampZoom(nextZoom);
    props.onViewportChange({
      zoom: zoomed,
      x: px - ((px - x) * zoomed) / zoom,
      y: py - ((py - y) * zoomed) / zoom,
    });
  };

  const handleWheel = (event: WheelEvent) => {
    event.preventDefault();
    if (event.ctrlKey || event.metaKey) {
      zoomAround(event.clientX, event.clientY, props.viewport.zoom * Math.exp(-event.deltaY * WHEEL_ZOOM_SPEED));
      return;
    }
    const { x, y, zoom } = props.viewport;
    props.onViewportChange({ zoom, x: x - event.deltaX, y: y - event.deltaY });
  };

  const startPan = (event: PointerEvent) => {
    if (event.target !== surface && !(event.target as HTMLElement).classList.contains("world")) return;
    if (event.button !== 0 && event.button !== 1) return;
    event.preventDefault();
    surface.setPointerCapture(event.pointerId);
    surface.classList.add("panning");
    let last = { x: event.clientX, y: event.clientY };
    const move = (e: PointerEvent) => {
      const { x, y, zoom } = props.viewport;
      props.onViewportChange({ zoom, x: x + e.clientX - last.x, y: y + e.clientY - last.y });
      last = { x: e.clientX, y: e.clientY };
    };
    const stop = () => {
      surface.classList.remove("panning");
      surface.removeEventListener("pointermove", move);
      surface.removeEventListener("pointerup", stop);
      surface.removeEventListener("pointercancel", stop);
    };
    surface.addEventListener("pointermove", move);
    surface.addEventListener("pointerup", stop);
    surface.addEventListener("pointercancel", stop);
  };

  onMount(() => {
    surface.addEventListener("wheel", handleWheel, { passive: false });
    onCleanup(() => surface.removeEventListener("wheel", handleWheel));
  });

  return (
    <div
      ref={surface}
      class="canvas"
      onPointerDown={startPan}
      style={{
        "background-size": `${GRID * props.viewport.zoom}px ${GRID * props.viewport.zoom}px`,
        "background-position": `${props.viewport.x}px ${props.viewport.y}px`,
      }}
    >
      <div
        class="world"
        style={{
          transform:
            props.viewport.zoom === 1
              ? `translate(${props.viewport.x}px, ${props.viewport.y}px)`
              : `translate(${props.viewport.x}px, ${props.viewport.y}px) scale(${props.viewport.zoom})`,
        }}
      >
        {props.children}
      </div>
    </div>
  );
}
