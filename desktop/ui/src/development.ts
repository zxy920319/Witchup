import { computed, ref } from "vue";
import { defineStore } from "pinia";
import { invoke } from "@tauri-apps/api/core";

export type Run = {
  ticket: string;
  request: string;
  execution?: string;
  title?: string;
  key?: string;
  project?: string;
  phase: string;
  dispatchPhase?: string;
  turn: number;
  started?: number;
  summary?: string;
  branch?: string;
  changes?: string;
  blocked?: boolean;
  checkout?: string;
  agent?: string;
};
export const running = (r: Run) => ["reserved", "running"].includes(r.phase);
export const attention = (r: Run) => !running(r) && r.phase !== "done";
export function stage(r: Run) {
  switch (r.phase) {
    case "reserved":
      return "已领取 · 准备工作区";
    case "running":
      return r.turn
        ? "开发中 · 第 " + r.turn + " 轮"
        : "正在检查工单 · ticket-rubric";
    case "paused":
      return "已暂停 · 在 Hub 原票继续";
    case "stopped":
      return "已停止 · 保留本机修改";
    case "retryable":
      return "可恢复 · 在 Hub 原票继续";
    case "needs_input":
      return "需要你处理 · 请在 Hub 原票回答";
    case "waiting":
      return "等待外部条件 · 将自动重试";
    case "merge":
      return "等待合并 · 合并后自动核验关票";
    case "review":
      return r.blocked ? "需要处理 · 已回传" : "已回传 · 待核对交付";
    case "done":
      return r.dispatchPhase === "failed"
        ? "已关票 · 原派发失败，后续已收尾"
        : "已关票";
    case "pending":
      return "已保存 · 回执待核对";
    case "failed":
      return "执行失败";
    default:
      return "执行状态待核对";
  }
}
export const useDevelopment = defineStore("development", () => {
  const rows = ref<Run[]>([]),
    error = ref(false),
    busy = ref(false);
  const active = computed(() => rows.value.filter(running));
  const pending = computed(() => rows.value.filter(attention));
  let nextSync = 0;
  async function refresh(sync = false, localOnly = false) {
    if (busy.value || document.hidden) return;
    if (!localOnly && !sync && Date.now() >= nextSync && rows.value.some(r => ["failed","stopped","review","pending","retryable"].includes(r.phase))) sync = true;
    if (sync) nextSync = Date.now() + 60000;
    busy.value = true;
    try {
      const result = await invoke<Run[]>("development_history", { sync });
      if (!Array.isArray(result)) throw Error();
      rows.value = result;
      if (sync) error.value = false;
    } catch {
      error.value = true;
    } finally {
      busy.value = false;
    }
  }
  return { rows, active, pending, refresh, error, busy };
});
