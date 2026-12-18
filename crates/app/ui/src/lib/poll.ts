// Follows a background job's status from a page.
import { listen } from '@tauri-apps/api/event';

/** Calls `tick` over and over: every `fast` ms while `busy()` says work is
 *  running, every `slow` ms otherwise, and at once when any job starts.
 *  Calls never overlap. Returns a function that stops it. */
export function poller(tick: () => Promise<unknown>, busy: () => boolean, fast = 400, slow = 2000): () => void {
  let timer: ReturnType<typeof setTimeout> | undefined;
  let stopped = false;
  let inFlight = false;
  let again = false;
  const run = async () => {
    clearTimeout(timer);
    if (inFlight) {
      again = true;
      return;
    }
    inFlight = true;
    try {
      await tick();
    } catch {
      // A failed look is retried on the next tick.
    }
    inFlight = false;
    if (stopped) return;
    if (again) {
      again = false;
      run();
      return;
    }
    timer = setTimeout(run, busy() ? fast : slow);
  };
  const unlisten = listen('job-added', () => !stopped && run());
  run();
  return () => {
    stopped = true;
    clearTimeout(timer);
    unlisten.then((f) => f());
  };
}

/** `next` unless it equals `prev`, so an unchanged status redraws nothing. */
export function changed<T>(prev: T, next: T): T {
  return JSON.stringify(prev) === JSON.stringify(next) ? prev : next;
}

/** For lookups that follow what the user types or picks: only the answer
 *  to the newest call is used, so a slow older answer can't overwrite it.
 *  Failures of the newest call go to `fail` (default: ignored). */
export function latest() {
  let n = 0;
  return <T>(p: Promise<T>, use: (v: T) => void, fail: (e: unknown) => void = () => {}) => {
    const k = ++n;
    p.then(
      (v) => k === n && use(v),
      (e) => k === n && fail(e),
    );
  };
}
