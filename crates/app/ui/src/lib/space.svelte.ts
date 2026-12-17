// State of the Space page: the scan, the folder being looked at and the
// selection. The tree itself stays on the Rust side.
import { spaceApi, type Folder, type ScanStatus, type Suggestion, type TrashPlan } from './api';

export type View = 'treemap' | 'list' | 'files';

class SpaceState {
  status = $state<ScanStatus | null>(null);
  folder = $state<Folder | null>(null);
  path = $state<number[]>([]);
  /** Selected child indices of the open folder. */
  selected = $state<number[]>([]);
  view = $state<View>('treemap');
  input = $state('');
  error = $state<string | null>(null);
  suggestions = $state<Suggestion[]>([]);
  /** Drive whose main volume was scanned for its Space tab. */
  scannedFor = $state<string | null>(null);
  /** An open "move to trash" confirmation. */
  confirm = $state<{ generation: number; plans: TrashPlan[]; result: string[] | null } | null>(null);
  cleanupOpen = $state(false);
  private seen = -1;
  private timer: ReturnType<typeof setInterval> | null = null;

  async scan(path: string, forDrive: string | null = null) {
    this.error = null;
    this.input = path;
    this.scannedFor = forDrive;
    try {
      await spaceApi.start(path);
      this.path = [];
      this.selected = [];
      this.folder = null;
      this.poll();
    } catch (e) {
      this.error = String(e);
    }
  }

  /** Follows the scan until it ends, then loads what changed. */
  poll() {
    if (this.timer) return;
    const tick = async () => {
      const s = await spaceApi.status();
      this.status = s;
      if (s.generation !== this.seen && !s.running) {
        this.seen = s.generation;
        await this.load();
        this.suggestions = s.has_tree ? await spaceApi.cleanup() : [];
        this.demo();
      }
      if (!s.running && this.timer) {
        clearInterval(this.timer);
        this.timer = null;
      }
    };
    this.timer = setInterval(tick, 300);
    tick();
  }

  /** Debug builds (DISKSIGHT_DEMO), for screenshots: open a view or dialog. */
  demoMode: string | null = null;
  private demo() {
    const d = this.demoMode;
    if (!d || !this.folder) return;
    this.demoMode = null;
    if (d === 'list' || d === 'files') this.view = d;
    if (d === 'cleanup') this.cleanupOpen = true;
    if (d === 'trash') this.askTrash(this.suggestions.slice(0, 2).map((s) => s.path));
    if (d === 'select') this.selected = [0];
  }

  async load() {
    if (!this.status?.has_tree) {
      this.folder = null;
      return;
    }
    try {
      this.folder = await spaceApi.folder(this.path);
    } catch {
      this.path = [];
      this.folder = await spaceApi.folder([]);
    }
    this.selected = this.selected.filter((i) => i < (this.folder?.children.length ?? 0));
  }

  open(i: number) {
    this.path = [...this.path, i];
    this.selected = [];
    this.load();
  }

  up(levels = 1) {
    if (!this.path.length) return;
    this.path = this.path.slice(0, Math.max(0, this.path.length - levels));
    this.selected = [];
    this.load();
  }

  select(i: number, add: boolean) {
    if (add) this.selected = this.selected.includes(i) ? this.selected.filter((x) => x !== i) : [...this.selected, i];
    else this.selected = [i];
  }

  reveal(path: number[]) {
    spaceApi.reveal(path).catch((e) => (this.error = String(e)));
  }

  async askTrash(items: number[][]) {
    if (!items.length) return;
    const [generation, plans] = await spaceApi.trashPlan(items);
    this.confirm = { generation, plans, result: null };
  }

  async doTrash() {
    if (!this.confirm) return;
    const ok = this.confirm.plans.filter((p) => !p.problems.length).map((p) => p.path);
    try {
      this.confirm.result = await spaceApi.trashApply(this.confirm.generation, ok);
    } catch (e) {
      this.confirm.result = [`✗ ${e}`];
    }
    this.selected = [];
    this.seen = -1;
    this.poll();
  }
}

export const space = new SpaceState();
