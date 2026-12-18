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
  attributes: Attribute[];
}

export interface Attribute {
  id: number;
  name: string;
  current: number;
  worst: number;
  threshold: number | null;
  raw: number;
  failing: boolean;
  watch: boolean;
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
  langs: [string, string][];
}

export const api = {
  info: () => invoke<Info>('info'),
  translations: (lang: string) => invoke<Record<string, string>>('translations', { lang }),
  setSetting: (key: string, value: string) => invoke<void>('set_setting', { key, value }),
  setLanguage: (lang: string) => invoke<Record<string, string>>('set_language', { lang }),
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

// ---- Health

export interface Alert {
  level: Status;
  text: string;
}

export interface Series {
  label: string;
  points: [number, number, string][];
  from_zero: boolean;
  unit: string;
}

export interface Reading {
  when: string;
  status: Status;
  status_text: string;
  temp: number | null;
  hours: number | null;
}

export interface HistoryData {
  summary: string;
  count: number;
  alerts: Alert[];
  series: Series[];
  latest: Reading[];
  auto_on: boolean;
  auto_text: string;
}

export interface Identity {
  notes: string[];
  sections: { title: string; facts: [string, string][] }[];
}

export interface MapRow {
  kind: 'partition' | 'free' | 'whole';
  title: string;
  start: number;
  size: number;
  fs: string;
  label: string | null;
  mount: string | null;
  align: 'mib' | 'physical' | 'misaligned';
  align_text: string;
  facts: string[];
  stack: string[];
  notes: string[];
}

export interface StorageMap {
  style: string;
  disk_id: string | null;
  size: number;
  unallocated: number;
  warnings: string[];
  detailed: boolean;
  rows: MapRow[];
  suspicious: boolean;
}

export const healthApi = {
  history: (name: string) => invoke<HistoryData>('history', { name }),
  setAutoCheck: (on: boolean) => invoke<string>('set_auto_check', { on }),
  identity: (name: string) => invoke<Identity>('identity', { name }),
  storageMap: (name: string) => invoke<StorageMap>('storage_map', { name }),
  restartAsAdmin: (tab: string) => invoke<void>('restart_as_admin', { tab }),
  elevateAvailable: () => invoke<boolean>('elevate_available'),
};

// ---- Tests

export interface Vol {
  label: string;
  path: string;
  disk: string;
}

export interface PlanView {
  ok: boolean;
  text: string;
}

export interface SurfaceView {
  disk: string;
  finished: boolean;
  state: 'running' | 'stopped' | 'clean' | 'errors';
  state_text: string;
  line: string;
  fraction: number;
  error: string | null;
  cells: number[];
  square: string;
  legend: [string, number][];
  bad_count: number;
  bad_first: number[];
  slow_count: number;
}

export interface BenchView {
  finished: boolean;
  phase: string;
  fraction: number;
  error: string | null;
  cached: boolean;
  rows: { name: string; write: boolean; speed: number; speed_text: string; extra: string }[];
  curve: number[];
  curve_top: string;
  drop_note: string | null;
}

export interface VerifyView {
  finished: boolean;
  phase: string;
  line: string;
  fraction: number;
  error: string | null;
  cells: number[];
  square: string;
  legend: [number, string][];
  verdict: string | null;
  level: Status | '';
  kept: string | null;
}

export const testsApi = {
  volumes: () => invoke<Vol[]>('test_volumes'),
  surfaceStart: (name: string) => invoke<void>('surface_start', { name }),
  surfaceStop: () => invoke<void>('surface_stop'),
  surfaceStatus: (squares: number) => invoke<SurfaceView | null>('surface_status', { squares }),
  benchPlan: (dir: string, size: number) => invoke<PlanView>('bench_plan', { dir, size }),
  benchStart: (dir: string, size: number) => invoke<void>('bench_start', { dir, size }),
  benchStop: () => invoke<void>('bench_stop'),
  benchStatus: () => invoke<BenchView | null>('bench_status'),
  verifyPlan: (dir: string, amount: string, disk: string | null) => invoke<PlanView>('verify_plan', { dir, amount, disk }),
  verifyStart: (dir: string, amount: string, disk: string | null, keep: boolean) => invoke<void>('verify_start', { dir, amount, disk, keep }),
  verifyStop: () => invoke<void>('verify_stop'),
  verifyStatus: (squares: number) => invoke<VerifyView | null>('verify_status', { squares }),
};

// ---- Partitions

export interface PartRow {
  kind: 'part' | 'free';
  mark: '' | '+' | '~';
  number: number;
  start: number;
  end: number;
  size: string;
  type_label: string;
  name: string;
  bootable: boolean;
  free: number;
  grow_hint: string;
  free_hint: string;
}

export interface PartSeg {
  start: number;
  len: number;
  type_label: string;
  label: string;
  tip: string;
  mark: '' | '+' | '~';
}

export interface PartsView {
  image: string | null;
  error: string | null;
  blockers: string[];
  title: string;
  info: string;
  read_only: string | null;
  style: 'gpt' | 'mbr' | null;
  kinds: string[];
  rows: PartRow[];
  segs: PartSeg[];
  total: number;
  ops: string[];
  message: string | null;
  pending: boolean;
  backup_dir: string;
}

export interface TokenPlan {
  ok: boolean;
  text: string;
  token: number;
}

export interface Done {
  ok: boolean;
  text: string;
  growing: boolean;
}

export type OpSpec =
  | { kind: 'new'; free: number; size: string; type_idx: number; name: string }
  | { kind: 'grow'; number: number; size: string }
  | { kind: 'rename'; number: number; name: string }
  | { kind: 'set_type'; number: number; type_idx: number }
  | { kind: 'boot'; number: number; on: boolean }
  | { kind: 'delete'; number: number }
  | { kind: 'new_table'; gpt: boolean };

export const partsApi = {
  open: (disk: string | null, image: string | null, force: boolean) => invoke<PartsView>('parts_open', { disk, image, force }),
  view: () => invoke<PartsView>('parts_view'),
  push: (op: OpSpec) => invoke<PartsView>('parts_push', { op }),
  undo: () => invoke<PartsView>('parts_undo'),
  clear: () => invoke<PartsView>('parts_clear'),
  writePlan: () => invoke<TokenPlan>('parts_write_plan'),
  write: (disk: string | null, token: number) => invoke<Done>('parts_write', { disk, token }),
  growStatus: (disk: string | null) => invoke<{ finished: boolean; note: string; text: string } | null>('parts_grow_status', { disk }),
  restorePlan: (disk: string | null, file: string) => invoke<TokenPlan>('parts_restore_plan', { disk, file }),
  restore: (disk: string | null, token: number) => invoke<Done>('parts_restore', { disk, token }),
};

// ---- Recovery

export interface SituationView {
  id: number;
  title: string;
  blurb: string;
}

export interface StepView {
  title: string;
  detail: string;
  caution: boolean;
  tool: string | null;
  tool_label: string | null;
}

export interface ImgSource {
  path: string;
  label: string;
  disk: string | null;
}

export interface ImgView {
  finished: boolean;
  state: 'running' | 'done' | 'stopped' | 'bad';
  state_text: string;
  line: string;
  fraction: number;
  error: string | null;
  cells: number[];
  square: string;
  legend: [number, string][];
  dest: string;
}

export interface LostView {
  finished: boolean;
  line: string;
  fraction: number;
  error: string | null;
  summary: string;
  missing: number;
  read_only: string | null;
  found: { start: string; size: string; fs: string; label: string; by: string; state: 'in_table' | 'backup_only' | 'missing' }[];
  default_chosen: number[];
  image: string | null;
}

export const recApi = {
  situations: () => invoke<SituationView[]>('rec_situations'),
  steps: (id: number, disk: string | null) => invoke<StepView[]>('rec_steps', { id, disk }),
  imgSources: () => invoke<ImgSource[]>('img_sources'),
  imgSuggest: (source: string) => invoke<string | null>('img_suggest', { source }),
  imgPlan: (source: string, dest: string, retries: number) => invoke<TokenPlan>('img_plan', { source, dest, retries }),
  imgStart: (token: number) => invoke<void>('img_start', { token }),
  imgStop: () => invoke<void>('img_stop'),
  imgStatus: (squares: number) => invoke<ImgView | null>('img_status', { squares }),
  lostStart: (disk: string | null, image: string | null, deep: boolean) => invoke<void>('lost_start', { disk, image, deep }),
  lostStop: () => invoke<void>('lost_stop'),
  lostStatus: () => invoke<LostView | null>('lost_status'),
  lostStyle: (chosen: number[], gpt: boolean | null) => invoke<{ gpt: boolean; rebuild: boolean; overlap: boolean } | null>('lost_style', { chosen, gpt }),
  lostRestore: (chosen: number[], gpt: boolean) => invoke<string | null>('lost_restore', { chosen, gpt }),
  reportInfo: () => invoke<[string, string[]]>('report_info'),
  reportStart: (path: string) => invoke<void>('report_start', { path }),
  revealFile: (path: string) => invoke<void>('reveal_file', { path }),
  reportStatus: () => invoke<{ running: boolean; path: string | null; error: string | null } | null>('report_status'),
};

// ---- Recover files

export interface FilesStatus {
  reading: { line: string; fraction: number | null } | null;
  error: string | null;
  current: { label: string; raw: boolean; ssd: boolean } | null;
  generation: number;
  has_listing: boolean;
  total: number;
  deleted: number;
  note: string | null;
  check: { running: boolean; done: number; planned: number; good: number; gone: number } | null;
  selected: number;
  selected_bytes: number;
  copying: { line: string; fraction: number } | null;
  result: { ok: boolean; title: string; body: string; dest: string | null } | null;
}

export interface FileRow {
  i: number;
  name: string;
  folder: string;
  size: number;
  modified: number;
  deleted: boolean;
  cond: 'good' | 'damaged' | 'empty' | 'overwritten' | 'incomplete' | 'unsupported' | 'erased';
  cond_label: string;
  verdict: string | null;
  recoverable: boolean;
  picture: boolean;
  checked: boolean;
}

export interface FilesQuery {
  filter: string;
  all: boolean;
  hide_bad: boolean;
  kind: number | null;
  sort: 'best' | 'size' | 'date' | 'name';
  desc: boolean;
  offset: number;
  limit: number;
}

export interface FilePreview {
  i: number;
  name: string;
  path: string;
  size: number;
  cond_label: string;
  verdict: string;
  good: boolean | null;
  kind: 'picture' | 'text' | 'hex';
  text: string;
  truncated: boolean;
  recoverable: boolean;
}

export const filesApi = {
  sources: (refresh: boolean, disk: string | null) => invoke<[{ label: string; raw: boolean; ssd: boolean }[], number | null]>('files_sources', { refresh, disk }),
  addImage: (path: string) => invoke<number>('files_add_image', { path }),
  start: (idx: number, deep: boolean, freeOnly: boolean) => invoke<void>('files_start', { idx, deep, freeOnly }),
  stop: () => invoke<void>('files_stop'),
  status: () => invoke<FilesStatus>('files_status'),
  view: (q: FilesQuery) => invoke<{ shown: number; rows: FileRow[]; kinds: [number, string, number][]; damaged: number }>('files_view', { q }),
  tick: (i: number, on: boolean) => invoke<void>('files_tick', { i, on }),
  select: (q: FilesQuery, none: boolean) => invoke<void>('files_select', { q, none }),
  preview: (i: number) => invoke<FilePreview>('files_preview', { i }),
  picture: (i: number) => invoke<ArrayBuffer | number[]>('files_picture', { i }),
  suggestDest: () => invoke<string | null>('files_suggest_dest'),
  destProblems: (dest: string, only: number | null) => invoke<string[]>('files_dest_problems', { dest, only }),
  recover: (dest: string, only: number | null) => invoke<void>('files_recover', { dest, only }),
  clearResult: () => invoke<void>('files_clear_result'),
};

// ---- Clone

export type CloneSrc = { kind: 'disk'; name: string } | { kind: 'image'; path: string };
export interface DiskOption {
  name: string;
  title: string;
  desc: string;
  icon: string;
  locked: string | null;
  warn: string | null;
  /** Systems it looks like it holds (sources only). */
  systems: ('windows' | 'linux')[];
}
export interface ClonePlan {
  token: number;
  ok: boolean;
  text: string;
  after: string[];
  confirm: string;
  src: string;
  dst: string;
}
export interface CloneJob {
  finished: boolean;
  src: string;
  dst: string;
  phase: string;
  copy_fraction: number;
  copy_line: string;
  verifying: boolean;
  verify_fraction: number;
  verify_line: string;
  read_errors: number;
  stopping: boolean;
  result: 'done' | 'bad' | 'stopped' | 'failed' | null;
  title: string;
  body: string;
  reload_note: string | null;
  after: string[];
}

export const cloneApi = {
  sources: () => invoke<DiskOption[]>('clone_sources'),
  dests: (src: CloneSrc) => invoke<[string, DiskOption[]]>('clone_dests', { src }),
  plan: (src: CloneSrc, dest: string, grow: boolean) => invoke<ClonePlan>('clone_plan', { src, dest, grow }),
  start: (token: number, typed: string) => invoke<void>('clone_start', { token, typed }),
  stop: () => invoke<void>('clone_stop'),
  reset: () => invoke<void>('clone_reset'),
  status: () => invoke<CloneJob | null>('clone_status'),
};

// ---- Repair bad sectors

export interface RemapPlan {
  token: number;
  ok: boolean;
  text: string;
  confirm: string;
  has_bad: boolean;
}
export interface RemapView {
  finished: boolean;
  stopping: boolean;
  line: string;
  fraction: number;
  summary: string;
  result: 'fixed' | 'stopped' | 'still_bad' | 'failed' | null;
  error: string | null;
  counters: [string, string][];
  zeroed: [string, string] | null;
  failed: string[];
}

export const remapApi = {
  plan: (disk: string, refreshSlow: boolean) => invoke<RemapPlan>('remap_plan', { disk, refreshSlow }),
  start: (disk: string, token: number, typed: string, understood: boolean) => invoke<void>('remap_start', { disk, token, typed, understood }),
  stop: () => invoke<void>('remap_stop'),
  close: () => invoke<void>('remap_close'),
  status: () => invoke<RemapView | null>('remap_status'),
};
