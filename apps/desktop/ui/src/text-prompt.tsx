import { createSignal, onMount } from "solid-js";

export type TextPromptConfig = {
  label: string;
  placeholder: string;
  initial?: string;
  hint?: string;
  onSubmit: (value: string) => void;
};

export function TextPrompt(props: { config: TextPromptConfig; onCancel: () => void }) {
  let input!: HTMLInputElement;
  const [text, setText] = createSignal(props.config.initial ?? "");

  onMount(() => {
    input.focus();
    input.select();
  });

  return (
    <div class="prompt-backdrop" onPointerDown={(e) => e.target === e.currentTarget && props.onCancel()}>
      <form
        class="prompt"
        onSubmit={(e) => {
          e.preventDefault();
          const value = text().trim();
          if (value) props.config.onSubmit(value);
        }}
        onKeyDown={(e) => e.key === "Escape" && props.onCancel()}
      >
        <label for="text-prompt-input">{props.config.label}</label>
        <input
          id="text-prompt-input"
          ref={input}
          placeholder={props.config.placeholder}
          value={text()}
          onInput={(e) => setText(e.currentTarget.value)}
          spellcheck={false}
          autocomplete="off"
        />
        <p class="prompt-hint">{props.config.hint ?? "enter to confirm · esc to cancel"}</p>
      </form>
    </div>
  );
}
