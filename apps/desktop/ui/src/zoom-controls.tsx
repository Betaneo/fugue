import { MinusIcon, PlusIcon, ScanIcon } from "lucide-solid";

type ZoomControlsProps = {
  zoom: number;
  onZoomBy: (factor: number) => void;
  onReset: () => void;
  onFit: () => void;
};

const STEP = 1.2;

export function ZoomControls(props: ZoomControlsProps) {
  return (
    <div class="zoom-controls">
      <button class="icon-button" title="fit everything" onClick={props.onFit}>
        <ScanIcon size={15} />
      </button>
      <span class="zoom-divider" />
      <button class="icon-button" title="zoom out" onClick={() => props.onZoomBy(1 / STEP)}>
        <MinusIcon size={15} />
      </button>
      <button class="zoom-value" title="reset to 100%" onClick={props.onReset}>
        {Math.round(props.zoom * 100)}%
      </button>
      <button class="icon-button" title="zoom in" onClick={() => props.onZoomBy(STEP)}>
        <PlusIcon size={15} />
      </button>
    </div>
  );
}
