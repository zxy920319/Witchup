import { defineStore } from "pinia";
import { computed, ref } from "vue";
import { invoke } from "@tauri-apps/api/core";

export interface Scan {
  quick?: boolean;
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
  startup_check?: "checking" | "matched" | "mismatch" | "unavailable" | null;
  capacity_notice?: string | null;
  sequence: number;
  paused: boolean;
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
    selected.value = id;
    filter.value = "";
    duplicates.value = false;
    models.value = false;
    large.value = false;
    await load();
  }
  const files = ref<FileItem[]>([]);
  const more = ref(false);
  const error = ref("");
  const offset = ref(0);
  const duplicates = ref(false),
    large = ref(false);
  const scanMinimum = ref(0);
  const minimum = computed(() =>
    duplicates.value ? (large.value ? 16 * 1024 * 1024 : 0) : null,
  );
  const models = ref(false);
  const filter = ref("");
  const pending = ref(false);
  const busy = computed(() => pending.value || state.value.busy);
  let generation = 0;
  async function load(start = 0) {
    const current = ++generation,
      onlyModels = models.value,
      onlyDuplicates = minimum.value,
      query = filter.value;
    const id = last.value?.id;
    files.value = [];
    more.value = false;
    offset.value = start;
    if (!id) return;
    try {
      const result = await invoke<FileItem[]>("results", {
        id,
        filter: query,
        models: onlyModels,
        ...(onlyDuplicates !== null ? { duplicateMin: onlyDuplicates } : {}),
        offset: start,
      });
      if (
        current === generation &&
        minimum.value === onlyDuplicates &&
        models.value === onlyModels &&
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
        models.value === onlyModels &&
        filter.value === query
      )
        error.value = String(e);
    }
  }
  const lastSnapshotAt = ref(0);
  async function refresh() {
    try {
      const requestedAt = Date.now();
      const next = await invoke<Snapshot>("snapshot");
      if (next.sequence >= state.value.sequence)
        lastSnapshotAt.value = Math.max(lastSnapshotAt.value, requestedAt);
      const previous = state.value;
      if (next.sequence <= previous.sequence) return;
      state.value = next;
      if (previous.sequence < 0 || !next.busy) {
        const id = last.value?.id;
        const rows = await invoke<Scan[]>("scans");
        if (state.value.sequence !== next.sequence) return;
        if (previous.busy && !next.busy) selected.value = null;
        if (
          rows.find((s) => s.status === "complete" || s.status === "partial")
            ?.id !== latest.value?.id
        )
          selected.value = null;
        history.value = rows;
        if (id !== last.value?.id) await load();
      }
    } catch (e) {
      error.value = String(e);
    }
  }
  async function start(hash: boolean, reconcile = false) {
    if (busy.value || state.value.paused || !state.value.ready) return;
    pending.value = true;
    error.value = "";
    try {
      if (
        await invoke<boolean>("pick_scan", {
          hash,
          reconcile,
          ...(hash && scanMinimum.value ? { minimum: scanMinimum.value } : {}),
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
    try {
      await invoke("cancel");
      await refresh();
    } catch (e) {
      error.value = String(e);
    }
  }
  return {
    lastSnapshotAt,
    state,
    history,
    archived,
    reopen,
    last,
    files,
    more,
    error,
    offset,
    filter,
    models,
    duplicates,
    large,
    minimum,
    scanMinimum,
    busy,
    pending,
    load,
    start,
    cancel,
    refresh,
  };
});
