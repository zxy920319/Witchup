import { defineStore } from "pinia";
import { computed, onScopeDispose, ref } from "vue";
import { invoke } from "@tauri-apps/api/core";

export interface Scan {
  quick?: boolean;
  content_check?: boolean;
  ranges?: string[];
  available?: boolean;
  id: number;
  started: number;
  change?: {
    added: number;
    removed: number;
    resized: number;
    delta: number;
    same_size?: { changed: number; unverified: number } | null;
  };
  status: string;
  files: number;
  bytes: number;
  allocated: number | null;
  excluded: number;
  links: number;
  offline: number;
  journal_directories?: number;
  mft_directories?: number;
  usn_checked?: number;
  reused?: number;
  errors: number;
}
interface FileItem {
  entry: number;
  advice?: string | null;
  path: string;
  bytes: number;
  allocated: number | null;
  category: string;
  precision?: string | null;
  duplicate: boolean;
  group_id?: number | null;
}
interface Snapshot {
  scan_generation?: number | null;
  remaining_roots?: number;
  model_batch?: number | null;
  handoff_check?: "checking" | "matched" | "mismatch" | "unavailable" | null;
  batch?: {
    request: string;
    ticket: string;
    tool: string;
    status: string;
    count: number | null;
    card: import("./Proposal.vue").Proposal | null;
    recipient: string | null;
  }[];
  copy?: {
    phase: string;
    files: number;
    bytes: number;
    verified: number;
    copied: number;
    rechecked: number;
  };
  schedule?: {
    origin: string | null;
    project: string;
    ticket: string;
    execution: string;
    request: string;
    tool: string;
    paired_locally: boolean;
    device?: string;
  } | null;
  pairing?: boolean;
  binding_event?: {
    state: "confirmed" | "unconfirmed" | "revoked";
    at: number;
  } | null;
  schedule_error?: boolean;
  proposal?: import("./Proposal.vue").Proposal | null;
  startup_check?:
    "checking" | "matched" | "expired" | "mismatch" | "unavailable" | null;
  capacity_notice?: string | null;
  sequence: number;
  paused: boolean;
  start_settings?: boolean;
  busy: boolean;
  ready: boolean;
  progress: Scan | null;
  failure: boolean;
}
export const useInventory = defineStore("inventory", () => {
  const state = ref<Snapshot>({
    sequence: -1,
    busy: false,
    ready: false,
    paused: false,
    progress: null,
    failure: false,
  });
  const history = ref<Scan[]>([]);
  const latest = computed(() =>
    history.value.find(
      (s) => s.status === "complete" || s.status === "partial",
    ),
  );
  const selected = ref<number | null>(null);
  const last = computed(
    () => history.value.find((s) => s.id === selected.value) ?? latest.value,
  );
  const archived = computed(() => last.value?.id !== latest.value?.id);
  async function reopen(id: number | null) {
    mapDirs.value=[];selected.value = id;
    filter.value = "";
    duplicates.value = false;
    modelsOnly.value = false;
    await load();
  }
  const files = ref<FileItem[]>([]);
  const more = ref(false);
  const error = ref("");
  const offset = ref(0);
  const duplicates = ref(false);
  const excludedRecommendations=ref<string[]>([]), mapDirs=ref<string[]>([])
  const quickProject=ref<{id:number,index:number,path:string}>();
  const cleanDraft=ref({wanted:["files"],choices:{} as Record<string,boolean>,tickets:{} as Record<string,string>, expanded:{} as Record<string,boolean>});
  const cleanRecent=ref(false),cleanDays=ref(30);
  const withDocker=ref(false),dockerPending=ref(false);
  const knownGroups=ref<Record<string,string>>({});
  const scanMinimum = ref(0);
  const draftChoices=ref<number[][]>([]);
  const minimum = computed(() =>
    duplicates.value && last.value?.content_check && !last.value.quick ? 0 : null,
  );
  const filter = ref("");
  const modelsOnly = ref(false);
  async function showModels(value: boolean) {
    if (modelsOnly.value === value) return;
    modelsOnly.value = value;
    await load();
  }
  const pending = ref(false);
  const busy = computed(() => pending.value || state.value.busy);
  let generation = 0;
  let retryPage = false;
  let retryHistory = false;
  let refreshError = "";
  const stale = ref(false);
  let freshness = 0,
    issued = 0,
    settled = 0;
  onScopeDispose(() => clearTimeout(freshness));
  function invalidateSnapshot() {
    // Drop reads issued before the visibility change, including equal sequences.
    settled = ++issued;
    clearTimeout(freshness);
    stale.value = true;
    const clear = (card: Snapshot["proposal"]) =>
      card ? { ...card, prompt: null, answer: null, preview: undefined } : null;
    state.value = {
      ...state.value,
      proposal: clear(state.value.proposal),
      batch: state.value.batch?.map((row) => ({
        ...row,
        card: clear(row.card),
      })),
    };
  }
  async function read<T>(request: Promise<T>, label: string) {
    let timer = 0;
    try {
      return await Promise.race([
        request,
        new Promise<never>((_, reject) => {
          timer = window.setTimeout(
            () => reject(new Error(label + "查询超时")),
            6000,
          );
        }),
      ]);
    } finally {
      clearTimeout(timer);
    }
  }
  async function snapshot() {
    const serial = ++issued;
    try {
      const next = await read(invoke<Snapshot>("snapshot"), "本机状态");
      if (serial < settled || next.sequence < state.value.sequence) return;
      settled = serial;
      stale.value = false;
      clearTimeout(freshness);
      freshness = window.setTimeout(() => {
        stale.value = true;
      }, 6000);
      return { next, serial };
    } catch (error) {
      if (serial < settled) return;
      settled = serial;
      stale.value = true;
      throw error;
    }
  }
  async function load(start = 0) {
    const current = ++generation,
      onlyModels = modelsOnly.value,
      onlyDuplicates = minimum.value,
      query = filter.value;
    const id = last.value?.id;
    retryPage = false;
    files.value = [];
    more.value = false;
    offset.value = start;
    if (!id) return;
    try {
      const result = await read(
        invoke<FileItem[]>("results", {
          id,
          filter: query, ...(mapDirs.value.length?{prefix:mapDirs.value.join("\\")+"\\"}:{}),
          models: onlyModels,
          ...(onlyDuplicates !== null ? { duplicateMin: onlyDuplicates } : {}),
          offset: start,
        }),
        "文件列表",
      );
      if (
        current === generation &&
        minimum.value === onlyDuplicates &&
        modelsOnly.value === onlyModels &&
        filter.value === query &&
        last.value?.id === id
      ) {
        files.value = result.slice(0, 50);
        more.value = result.length > 50;
        error.value = "";
      }
    } catch (e) {
      if (
        current === generation &&
        minimum.value === onlyDuplicates &&
        modelsOnly.value === onlyModels &&
        filter.value === query &&
        last.value?.id === id
      ) {
        retryPage = true;
        error.value = String(e);
      }
    }
  }
  const lastSnapshotAt = ref(0);
  let readingHistory = false;
  async function refresh(background = false) {
    if (document.hidden) return;
    try {
      const requestedAt = Date.now();
      const readback = await snapshot();
      if (!readback || readback.serial !== settled || document.hidden) return;
      const { next } = readback;
      const previous = state.value;
      if (next.sequence < previous.sequence) return;
      lastSnapshotAt.value = Math.max(lastSnapshotAt.value, requestedAt);
      const changed = next.sequence > previous.sequence;
      if (changed) {
        if (previous.busy && !next.busy) selected.value = null;
        state.value = next;
      }
      else if (previous.proposal || next.proposal)
        state.value.proposal = next.proposal;
      const needsHistory = changed && (previous.sequence < 0 || !next.busy);
      if (readingHistory) {
        retryHistory ||= needsHistory;
        return;
      }
      const update = refreshInventory(next, needsHistory);
      if (!background) await update;
    } catch (e) {
      refreshError = String(e);
      error.value = refreshError;
    }
  }
  async function refreshInventory(next: Snapshot, needsHistory: boolean) {
    const fetchHistory = retryHistory || needsHistory;
    try {
      if (fetchHistory) {
        readingHistory = true;
        retryHistory = false;
        const id = last.value?.id;
        const rows = await read(invoke<Scan[]>("scans"), "盘点历史");
        if (state.value.sequence !== next.sequence) {
          retryHistory = true;
          return;
        }
        if (rows.find(s => s.status === "complete" || s.status === "partial")?.id !== latest.value?.id) {selected.value = null;mapDirs.value=[];excludedRecommendations.value=[]}
        if (!next.busy && !["complete", "partial"].includes(rows[0]?.status ?? "")) dockerPending.value = false;
        history.value = rows;
        if (!last.value?.content_check || last.value.quick) duplicates.value = false;
        if (id !== last.value?.id) {
          await load();
          return;
        }
      }
      if (error.value === refreshError) error.value = "";
      refreshError = "";
      if (retryPage) await load(offset.value);
    } catch (e) {
      if (fetchHistory) retryHistory = true;
      refreshError = String(e);
      error.value = refreshError;
    } finally {
      if (fetchHistory) readingHistory = false;
    }
  }
  async function start(
    hash: boolean,
    reconcile = false,
    excludePrivate = false, minimumMiB=scanMinimum.value,
  ) {
    if (stale.value || busy.value || state.value.paused || !state.value.ready)
      return;
    pending.value = true;
    error.value = "";
    try {
      if (
        await invoke<boolean>("pick_scan", {
          hash, excludePrivate,
          reconcile,
          ...(hash && minimumMiB ? { minimum: minimumMiB } : {}),
        })
      )
        await refresh();
    } catch (e) {
      error.value = String(e);
    } finally {
      pending.value = false;
    }
  }
  async function cancel() {
    const generation = state.value.scan_generation;
    if (!state.value.busy || !generation) return;
    try {
      const accepted = await invoke<boolean>("cancel", { generation });
      await refresh();
      if (!accepted && !stale.value)
        error.value = "原扫描已结束或正在取消，未停止其他扫描。";
    } catch (e) {
      error.value = String(e);
    }
  }
  return {
    invalidateSnapshot,
    lastSnapshotAt,
    state,
    stale,
    history,
    latest,
    archived,
    reopen,
    last,
    files,
    more,
    error,
    offset,
    filter,
    modelsOnly,
    showModels,
    duplicates,
    minimum,
    scanMinimum,
    draftChoices,quickProject,excludedRecommendations,mapDirs,cleanDraft,cleanRecent,cleanDays,withDocker,dockerPending,knownGroups,
    busy,
    pending,
    load,
    start,
    cancel,
    refresh,
  };
});
