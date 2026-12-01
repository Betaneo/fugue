import { Channel, invoke } from "@tauri-apps/api/core";

export type TermSize = { rows: number; cols: number };

export type TerminalStatus = { state: "running" } | { state: "exited"; code: number | null };

export type TerminalInfo = {
  id: string;
  name: string;
  command: string[];
  cwd: string;
  status: TerminalStatus;
  is_conductor: boolean;
  role: string | null;
};

export type RoleInfo = { id: string; name: string; prompt: string; used_by: string[] };

export const NOTE_COLORS = ["yellow", "green", "blue", "pink", "purple", "gray"] as const;
export type NoteColor = (typeof NOTE_COLORS)[number];

export type NoteInfo = {
  id: string;
  name: string;
  color: NoteColor;
  fixed_name: boolean;
  locked: boolean;
  stack_id?: string | null;
  stack?: string | null;
  linked_file?: string | null;
  updated_at: number;
  updated_by: string | null;
};

export type StackInfo = {
  id: string;
  name: string;
  note_ids: string[];
};

export type NoteText = {
  note: NoteInfo;
  content: string;
  numbered: string;
};

export type Connection = { a: string; b: string };

export type Hello = { protocol_version: number; daemon_version: string };

export type Attached = { info: TerminalInfo; size: TermSize; snapshot: string };

export type TerminalEvent =
  | { terminal: string; event: "output"; data: string }
  | { terminal: string; event: "exited"; code: number | null }
  | { terminal: string; event: "replaced" };

const encoder = new TextEncoder();

export function encodeBase64(bytes: Uint8Array): string {
  let binary = "";
  for (const byte of bytes) binary += String.fromCharCode(byte);
  return btoa(binary);
}

export function decodeBase64(text: string): Uint8Array {
  const binary = atob(text);
  const bytes = new Uint8Array(binary.length);
  for (let i = 0; i < binary.length; i++) bytes[i] = binary.charCodeAt(i);
  return bytes;
}

function call<T>(method: string, params?: unknown): Promise<T> {
  return invoke<T>("daemon_call", { method, params: params ?? null });
}

export const daemon = {
  hello: () => call<Hello>("hello"),
  list: () => call<TerminalInfo[]>("list"),
  spawn: (name: string, command: string[], cwd: string | null, size: TermSize) =>
    call<TerminalInfo>("spawn", { name, command, cwd, size }),
  sendText: (target: string, text: string) => call<null>("send", { target, data: encodeBase64(encoder.encode(text)) }),
  sendBinary: (target: string, binary: string) => call<null>("send", { target, data: btoa(binary) }),
  resize: (target: string, size: TermSize) => call<null>("resize", { target, size }),
  kill: (target: string) => call<null>("kill", { target }),
  connections: () => call<Connection[]>("connections"),
  roles: () => call<RoleInfo[]>("roles"),
  assignRole: (target: string, role: string | null) => call<TerminalInfo>("role_assign", { target, role }),
  notes: () => call<NoteInfo[]>("notes"),
  stacks: () => call<StackInfo[]>("stacks"),
  noteCreate: (content = "", opts?: { name?: string; color?: NoteColor; stack?: string }) =>
    call<NoteInfo>("note_create", { content, ...opts }),
  noteImport: (path: string, copy = false) => call<NoteInfo>("note_import", { path, copy }),
  noteRead: (name: string) => call<NoteText>("note_read", { name }),
  noteWrite: (name: string, content: string) => call<NoteInfo>("note_write", { name, content }),
  noteStyle: (name: string, style: { rename?: string; color?: NoteColor; locked?: boolean }) =>
    call<NoteInfo>("note_style", { name, ...style }),
  noteStack: (name: string, stack?: string) => call<NoteInfo>("note_stack", { name, stack }),
  noteUnstack: (name: string) => call<NoteInfo>("note_unstack", { name }),
  noteDelete: (name: string) => call<string[]>("note_delete", { name }),
  noteDeleteStack: (stack: string) => call<string[]>("note_delete", { stack }),
  connect: (a: string, b: string) => call<null>("connect", { a, b }),
  disconnect: (a: string, b: string) => call<null>("disconnect", { a, b }),
  setConductor: (target: string, enabled: boolean) => call<TerminalInfo>("set_conductor", { target, enabled }),
  socket: () => invoke<string>("daemon_socket"),
  session: () => invoke<number>("daemon_session"),

  attach(terminalId: string, onEvent: (event: TerminalEvent) => void): Promise<Attached> {
    const channel = new Channel<TerminalEvent>();
    channel.onmessage = onEvent;
    return invoke<Attached>("attach_terminal", { terminalId, onEvent: channel });
  },

  detach: (terminalId: string) => invoke<void>("detach_terminal", { terminalId }),
};
