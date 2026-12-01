export type Frame = { x: number; y: number; width: number; height: number };
export type Viewport = { x: number; y: number; zoom: number };

const LAYOUT_KEY = "fugue.layout.v1";
const VIEWPORT_KEY = "fugue.viewport.v1";

export const DEFAULT_FRAME_SIZE = { width: 640, height: 400 };
export const MIN_FRAME_SIZE = { width: 280, height: 160 };
export const ZOOM_RANGE = { min: 0.25, max: 2 };

function readJson<T>(key: string, fallback: T): T {
  try {
    const raw = localStorage.getItem(key);
    return raw ? (JSON.parse(raw) as T) : fallback;
  } catch {
    return fallback;
  }
}

function writeJson(key: string, value: unknown) {
  try {
    localStorage.setItem(key, JSON.stringify(value));
  } catch {
    return;
  }
}

export const loadFrames = () => readJson<Record<string, Frame>>(LAYOUT_KEY, {});
export const saveFrames = (frames: Record<string, Frame>) => writeJson(LAYOUT_KEY, frames);
export const loadViewport = () => readJson<Viewport>(VIEWPORT_KEY, { x: 80, y: 80, zoom: 1 });
export const saveViewport = (viewport: Viewport) => writeJson(VIEWPORT_KEY, viewport);

export function clampZoom(zoom: number) {
  return Math.min(ZOOM_RANGE.max, Math.max(ZOOM_RANGE.min, zoom));
}

export function placeNewFrame(viewport: Viewport, screen: { width: number; height: number }, index: number): Frame {
  const centerX = (screen.width / 2 - viewport.x) / viewport.zoom;
  const centerY = (screen.height / 2 - viewport.y) / viewport.zoom;
  const offset = (index % 6) * 28;
  return {
    x: Math.round(centerX - DEFAULT_FRAME_SIZE.width / 2 + offset),
    y: Math.round(centerY - DEFAULT_FRAME_SIZE.height / 2 + offset),
    ...DEFAULT_FRAME_SIZE,
  };
}
