import { isTauri } from '@tauri-apps/api/core';
import { demoBridge } from './demo';
import { tauriBridge } from './tauri';
import type { Bridge } from './types';

/**
 * The real backend inside Tauri, the fixture preview in a browser (or with
 * `--demo`). The choice is final for the session: `tauri dev -- --demo` is
 * reported by `info().demo` and switched before the UI renders.
 */
export async function createBridge(): Promise<Bridge> {
  if (!isTauri()) return demoBridge();
  const bridge = tauriBridge();
  const info = await bridge.info();
  return info.demo ? demoBridge() : bridge;
}

export * from './types';
