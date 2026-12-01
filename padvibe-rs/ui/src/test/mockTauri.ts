import { emit } from '@tauri-apps/api/event';
import { mockIPC } from '@tauri-apps/api/mocks';

/** A command result, or a function computing it from the invoke arguments. */
export type Handler =
  | ((args: Record<string, unknown>) => unknown)
  | string
  | number
  | boolean
  | null
  | object;

export interface TauriMock {
  /** Every non-event command invoked so far, in order. */
  calls: { cmd: string; args: Record<string, unknown> }[];
  /** Arguments of the most recent call to `cmd`, or undefined. */
  lastArgs(cmd: string): Record<string, unknown> | undefined;
  /** Deliver a backend event to every `listen` handler. */
  emit(event: string, payload?: unknown): Promise<void>;
}

/**
 * Mock the Tauri IPC layer for a test. `handlers` maps a command name to its
 * result (or a function of the args); unknown commands resolve to undefined.
 * Mocks are cleared after each test by `src/test/setup.ts`.
 */
export function mockTauri(handlers: Record<string, Handler> = {}): TauriMock {
  const calls: TauriMock['calls'] = [];
  mockIPC(
    (cmd, payload) => {
      const args = (payload ?? {}) as Record<string, unknown>;
      calls.push({ cmd, args });
      const h = handlers[cmd];
      return typeof h === 'function' ? h(args) : h;
    },
    { shouldMockEvents: true },
  );
  return {
    calls,
    lastArgs: (cmd) => calls.filter((c) => c.cmd === cmd).at(-1)?.args,
    emit: (event, payload) => emit(event, payload),
  };
}
