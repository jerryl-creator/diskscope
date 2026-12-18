// What the whole interface shares: drives, the picked drive and page,
// health results and running jobs.
import { listen } from '@tauri-apps/api/event';
import { api, type Drive, type Health, type Info, type Job } from './api';
import { setTable } from './i18n';
import { space } from './space.svelte';

const TABS: Tab[] = ['overview', 'space', 'health', 'tests', 'partitions', 'recover'];

/** Pages of a drive, shown as tabs. */
export type Tab = 'overview' | 'space' | 'health' | 'tests' | 'partitions' | 'recover';
/** What the inspector (right pane) shows about the selected item. */
export interface Inspect {
  icon: string;
  title: string;
  /** A line under the title. */
  sub?: string;
  color?: string;
  /** Key facts, as label and value. */
  facts: [string, string][];
  /** Coloured notes: [colour, text]. */
  notes?: [string, string][];
  /** A bar under the title, 0..1. */
  frac?: number;
  actions?: { icon: string; label: string; run: () => void; danger?: boolean }[];
}

/** What the window shows: a drive's pages, all drives, or any folder. */
export type Place = 'drive' | 'all' | 'folders';

/** The pages of a drive, in the top bar: id, icon, label. */
export const PAGES: [Tab, string, string][] = [
  ['overview', 'HOUSE', 'Overview'],
  ['space', 'CHART_PIE_SLICE', 'Space'],
  ['health', 'HEARTBEAT', 'Health'],
  ['tests', 'GAUGE', 'Tests'],
  ['partitions', 'SQUARES_FOUR', 'Partitions'],
  ['recover', 'LIFEBUOY', 'Recover'],
];

/** Each page's sub-pages, shown in the bar under the top bar; the first is the default. */
export const SUBS: Partial<Record<Tab, [string, string, string][]>> = {
  health: [
    ['smart', 'HEARTBEAT', 'SMART'],
    ['history', 'CHART_LINE_UP', 'History'],
    ['info', 'IDENTIFICATION_CARD', 'Drive info'],
    ['map', 'TREE_STRUCTURE', 'Storage map'],
  ],
  tests: [
    ['surface', 'GRID_FOUR', 'Surface scan (read-only)'],
    ['speed', 'LIGHTNING', 'Speed'],
    ['verify', 'SHIELD_CHECK', 'Fill & verify'],
  ],
  recover: [
    ['assistant', 'COMPASS', 'Assistant'],
    ['image', 'COPY', 'Image disk'],
    ['lost', 'MAGNIFYING_GLASS', 'Lost partitions'],
    ['files', 'ARROW_U_UP_LEFT', 'Recover files'],
    ['clone', 'COPY', 'Clone'],
    ['report', 'CLIPBOARD_TEXT', 'Report'],
  ],
};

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
  /** The sub-page shown on each page (SUBS); kept when switching drives. */
  subs = $state<Record<string, string>>({});
  /** Bumped by go(), so the page opens again on its sub-page. */
  navGen = $state(0);
  /** The settings pop-over. */
  settingsOpen = $state(false);
  /** The selected item, shown in the inspector; null shows the drive. */
  inspect = $state<Inspect | null>(null);
  /** Whether the inspector pane is shown. */
  inspectorOpen = $state(true);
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
    // Debug screenshots (DISKSIGHT_DEMO): open the page and sub-page shown.
    const demo = this.info.demo ?? '';
    const testDemo = ['surface', 'speed', 'verify', 'repair'].includes(demo);
    if (demo === 'settings') this.settingsOpen = true;
    if (['history', 'info', 'map'].includes(demo)) {
      this.tab = 'health';
      this.subs.health = demo;
    } else if (demo.startsWith('parts')) {
      this.tab = 'partitions';
    } else if (['assistant', 'image', 'lost', 'report', 'recfiles', 'recgrid', 'clone', 'clone-windows', 'clone-linux'].includes(demo)) {
      this.tab = 'recover';
      this.subs.recover = demo.startsWith('rec') ? 'files' : demo.startsWith('clone') ? 'clone' : demo;
    } else if (testDemo) {
      this.tab = 'tests';
      this.subs.tests = demo === 'repair' ? 'surface' : demo;
      const i = this.drives.findIndex((d) => d.name === 'test0');
      if (i >= 0) this.sel = i;
    } else if (this.info.start_path) {
      this.place = 'folders';
      space.scan(this.info.start_path);
    } else if (start && (TABS as string[]).includes(start.split('/')[0])) {
      // A page and sub-page ("recover/clone"), e.g. after restarting as administrator.
      this.go(start);
    } else if (start === 'all' || start === 'folders') {
      this.place = start;
    } else if (start === 'recovery') {
      this.tab = 'recover';
    }
    this.pollJobs();
    listen('job-added', () => this.pollJobs());
  }

  async loadDrives() {
    try {
      const was = this.drives[this.sel]?.name;
      this.drives = await api.drives();
      this.driveError = null;
      // Keep the same drive selected when the list order changes.
      const i = this.drives.findIndex((d) => d.name === was);
      this.sel = i >= 0 ? i : Math.min(this.sel, Math.max(this.drives.length - 1, 0));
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

  private jobsKey = '';
  private jobsTimer: ReturnType<typeof setTimeout> | undefined;

  /** Follows background jobs: often while one runs, rarely when idle. The
   *  list is only replaced when it changed, so idle polls redraw nothing. */
  async pollJobs() {
    clearTimeout(this.jobsTimer);
    try {
      const jobs = await api.jobs();
      const key = JSON.stringify(jobs);
      if (key !== this.jobsKey) {
        this.jobsKey = key;
        this.jobs = jobs;
      }
    } catch {
      // Try again on the next tick.
    }
    this.jobsTimer = setTimeout(() => this.pollJobs(), this.jobs.length ? 400 : 1500);
  }

  pickDrive(i: number) {
    this.sel = i;
    this.place = 'drive';
    this.inspect = null;
  }

  /** Opens a page of the drive (and a sub-page), clearing the selection. */
  open(tab: Tab, sub?: string) {
    this.place = 'drive';
    this.tab = tab;
    if (sub) this.subs[tab] = sub;
    this.inspect = null;
  }

  /** Shows a place that isn't one drive. */
  openPlace(place: Place) {
    this.place = place;
    this.inspect = null;
  }

  /** Where the window is now, to reopen there ("recover/clone", "folders"). */
  here(): string {
    if (this.place !== 'drive') return this.place;
    const sub = this.subOf(this.tab);
    return sub ? `${this.tab}/${sub}` : this.tab;
  }

  /** The sub-page shown on `tab`. */
  subOf(tab: Tab): string {
    return this.subs[tab] ?? SUBS[tab]?.[0][0] ?? '';
  }

  /** Switches the language, Rust's text included. */
  async setLanguage(code: string) {
    setTable(await api.setLanguage(code));
    if (this.info) this.info.lang = code;
    this.langGen++;
  }

  /** Opens a page, as "tab" or "tab/sub" (job tray, assistant buttons). */
  go(page: string) {
    const [tab, sub] = page.split('/');
    if (tab === 'folders') {
      this.openPlace('folders');
      return;
    }
    if (!(TABS as string[]).includes(tab)) return;
    if (sub && SUBS[tab as Tab]?.some((x) => x[0] === sub)) this.subs[tab] = sub;
    this.navGen++;
    this.place = 'drive';
    this.tab = tab as Tab;
    this.inspect = null;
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
