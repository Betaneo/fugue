import { createSignal, onMount } from "solid-js";

type CommandPromptProps = {
  onSubmit: (command: string[]) => void;
  onCancel: () => void;
};

export function CommandPrompt(props: CommandPromptProps) {
  let input!: HTMLInputElement;
  const [text, setText] = createSignal("");

  onMount(() => input.focus());

  return (
    <div class="prompt-backdrop" onPointerDown={(e) => e.target === e.currentTarget && props.onCancel()}>
      <form
        class="prompt"
        onSubmit={(e) => {
          e.preventDefault();
          const command = text().trim().split(/\s+/).filter(Boolean);
          if (command.length) props.onSubmit(command);
        }}
        onKeyDown={(e) => e.key === "Escape" && props.onCancel()}
      >
        <label for="command-input">run a command in a new terminal</label>
        <input
          id="command-input"
          ref={input}
          placeholder="e.g. npm run dev"
          value={text()}
          onInput={(e) => setText(e.currentTarget.value)}
          spellcheck={false}
          autocomplete="off"
        />
        <p class="prompt-hint">enter to start · esc to cancel</p>
      </form>
    </div>
  );
}
