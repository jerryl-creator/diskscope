// What the whole interface shares: drives, the picked drive and page,
// health results and running jobs.
import { api, type Drive, type Health, type Info, type Job } from './api';
import { setTable } from './i18n';
import { space } from './space.svelte';

const TABS: Tab[] = ['overview', 'space', 'health', 'tests', 'partitions', 'recover'];

/** Pages of a drive, shown as tabs. */
export type Tab = 'overview' | 'space' | 'health' | 'tests' | 'partitions' | 'recover';
/** What the left column has picked: a drive, or one of the items below the list. */
export type Place = 'drive' | 'all' | 'folders' | 'recovery';

class AppState {
  info = $state<Info | null>(null);
  drives = $state<Drive[]>([]);
  driveError = $state<string | null>(null);
  sel = $state(0);
  place = $state<Place>('drive');
  tab = $state<Tab>('overview');
  /** Health per drive name; a string is the error. */
  health = $state<Record<string, Health | string>>({});
  jobs = $state<Job[]>([]);
  theme = $state('aurora');
  /** Bumped when the translations change, so text re-renders. */
  langGen = $state(0);

  drive = $derived(this.drives[this.sel] as Drive | undefined);

  async start() {
    this.info = await api.info();
    const theme = this.info.settings['theme'];
    if (theme) this.setTheme(theme.toLowerCase().replace(/ /g, '-'), false);
    if (this.info.lang !== 'en') setTable(await api.translations(this.info.lang));
    this.langGen++;
    await this.loadDrives();
    for (const d of this.drives) this.loadHealth(d.name);
    space.demoMode = this.info.demo;
    const start = this.info.start_tab;
    // Debug screenshots of the Tests page: the simulated drive, or a folder.
    const testDemo = ['surface', 'speed', 'verify'].includes(this.info.demo ?? '');
    if (testDemo) {
      this.tab = 'tests';
      const i = this.drives.findIndex((d) => d.name === 'test0');
      if (i >= 0) this.sel = i;
    } else if (this.info.start_path) {
      this.place = 'folders';
      space.scan(this.info.start_path);
    } else if (start && (TABS as string[]).includes(start)) {
      this.tab = start as Tab;
    } else if (start === 'all' || start === 'folders' || start === 'recovery') {
      this.place = start;
    }
    setInterval(() => this.pollJobs(), 400);
  }

  async loadDrives() {
    try {
      this.drives = await api.drives();
      this.driveError = null;
      if (this.sel >= this.drives.length) this.sel = 0;
    } catch (e) {
      this.driveError = String(e);
    }
  }

  async loadHealth(name: string, force = false) {
    try {
      const h = await api.health(name, force);
      this.health = { ...this.health, [name]: h };
    } catch (e) {
      this.health = { ...this.health, [name]: String(e) };
    }
  }

  async pollJobs() {
    this.jobs = await api.jobs();
  }

  pickDrive(i: number) {
    this.sel = i;
    if (this.place !== 'drive') {
      this.place = 'drive';
      this.tab = 'overview';
    }
  }

  setTheme(name: string, save = true) {
    this.theme = name;
    document.documentElement.dataset.theme = name;
    if (save) api.setSetting('theme', name.replace(/-/g, ' ')).catch(() => {});
  }
}

export const app = new AppState();

/** Used and total bytes of a drive's mounted filesystems. */
export function usage(d: Drive): { used: number; cap: number } {
  let used = 0;
  let cap = 0;
  for (const p of d.partitions) {
    if (p.fs_total != null && p.fs_free != null) {
      used += p.fs_total - p.fs_free;
      cap += p.fs_total;
    }
  }
  return { used, cap };
}

export function title(d: Drive): string {
  return d.model.trim() || d.name;
}
