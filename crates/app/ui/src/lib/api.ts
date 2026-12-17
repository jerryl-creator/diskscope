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
}

export const api = {
  info: () => invoke<Info>('info'),
  translations: (lang: string) => invoke<Record<string, string>>('translations', { lang }),
  setSetting: (key: string, value: string) => invoke<void>('set_setting', { key, value }),
  drives: () => invoke<Drive[]>('drives'),
  health: (name: string, force = false) => invoke<Health>('health', { name, force }),
  jobs: () => invoke<Job[]>('jobs'),
};
