// Calls into the Rust side (crates/app/src/main.rs) and the data it returns.
import { invoke } from '@tauri-apps/api/core';

export interface Partition {
  name: string;
  path: string;
  start: number;
  size: number;
  fs: string | null;
  mount: string | null;
  fs_total: number | null;
  fs_free: number | null;
}

export interface Drive {
  name: string;
  path: string;
  model: string;
  serial: string | null;
  kind: string;
  bus: string;
  size: number;
  logical_sector: number;
  physical_sector: number;
  removable: boolean;
  is_system: boolean;
  partitions: Partition[];
}

export type Status = 'good' | 'warning' | 'failing';

export interface Health {
  status: Status;
  status_text: string;
  notes: string[];
  temperature_c: number | null;
  power_on_hours: number | null;
  life_used: number | null;
  written: number | null;
  spare: number | null;
  facts: [string, string][];
}

export interface Job {
  id: number;
  icon: string;
  label: string;
  page: string;
  frac: number | null;
}

export interface Info {
  version: string;
  elevated: boolean | null;
  elevate_hint: string;
  lang: string;
  settings: Record<string, string>;
  start_tab: string | null;
  start_path: string | null;
  demo: string | null;
}

export const api = {
  info: () => invoke<Info>('info'),
  translations: (lang: string) => invoke<Record<string, string>>('translations', { lang }),
  setSetting: (key: string, value: string) => invoke<void>('set_setting', { key, value }),
  drives: () => invoke<Drive[]>('drives'),
  health: (name: string, force = false) => invoke<Health>('health', { name, force }),
  jobs: () => invoke<Job[]>('jobs'),
};

// ---- Space

export interface ScanStatus {
  root: string;
  running: boolean;
  files: number;
  bytes: number;
  errors: number;
  error: string | null;
  has_tree: boolean;
  generation: number;
  fast: boolean;
}

export interface Tile {
  idx: number | null;
  name: string;
  size: number;
  files: number;
  is_dir: boolean;
  cat: number;
  modified: number;
  partial: boolean;
  children: Tile[];
}

export interface Folder {
  path: number[];
  full: string;
  crumbs: string[];
  size: number;
  files: number;
  modified: number;
  partial: boolean;
  cats: number[];
  cat_names: string[];
  children: Tile[];
}

export interface Suggestion {
  path: number[];
  full: string;
  size: number;
  kind: string;
  why: string;
}

export interface Hit {
  path: number[];
  full: string;
  name: string;
  size: number;
  modified: number;
  cat: number;
}

export interface Found {
  hits: Hit[];
  count: number;
  bytes: number;
}

export interface TrashPlan {
  path: number[];
  full: string;
  size: number;
  files: number;
  problems: string[];
}

export const spaceApi = {
  start: (path: string) => invoke<void>('scan_start', { path }),
  cancel: () => invoke<void>('scan_cancel'),
  status: () => invoke<ScanStatus>('scan_status'),
  folder: (path: number[]) => invoke<Folder>('folder', { path }),
  cleanup: () => invoke<Suggestion[]>('cleanup'),
  find: (path: number[], text: string, category: number | null, olderDays: number | null) =>
    invoke<Found>('find_files', { path, text, category, olderDays }),
  trashPlan: (items: number[][]) => invoke<[number, TrashPlan[]]>('trash_plan', { items }),
  trashApply: (generation: number, items: number[][]) => invoke<string[]>('trash_apply', { generation, items }),
  reveal: (path: number[]) => invoke<void>('reveal', { path }),
  home: () => invoke<string>('home'),
};
