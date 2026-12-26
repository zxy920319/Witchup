import { language } from "./messages";
import {
  computed,
  onBeforeUnmount,
  ref,
  shallowRef,
  watch,
  type Ref,
} from "vue";
import { invoke } from "@tauri-apps/api/core";
import type { HubSelection } from "./hubProjects";

type Access = "workspace" | "legacy" | "revoked" | "expired" | "unknown";
type Connection =
  | "online"
  | "offline"
  | "client_unavailable"
  | "credential_inactive"
  | "denied"
  | "mismatch"
  | "unavailable";
interface Snapshot {
  access: Access;
  access_pending: boolean | null;
  action: string;
  checked_at: number;
  expires_at: number | null;
}
interface Report {
  connection: Connection;
  last_verified: Snapshot | null;
}
const labels: Record<Access, string> = {
  workspace: "已授权",
  legacy: "旧版授权",
  revoked: "已撤销",
  expired: "已过期",
  unknown: "待核实",
};
const problems: Partial<Record<Connection, string>> = {
  credential_inactive: "凭据已失效。请到 Hub 核对授权是否到期或已撤销。",
  client_unavailable: "无法核验本机 Client。请检查组件版本，本机功能仍可使用。",
  mismatch: "连接身份已变化。请刷新项目列表，核对工作区和设备。",
  denied: "当前连接无法读取授权状态。请到 Hub 核对这台电脑上的 Codex。",
  unavailable: "暂时无法核对，请检查 Hub 连接后刷新状态。",
};
const conditions: Record<string, string> = {
  denied: "当前操作受限，请到 Hub 核对访问范围。",
  owner_required: "这次操作需你到 Hub 确认。",
  occupied: "任务正由其他会话处理，请返回原会话。",
  continuable: "任务可以接续，请先核对原会话。",
  unsupported: "当前版本不支持核对这项操作，请检查组件版本。",
};

export function useWorkspaceAccess(
  enabled: Ref<boolean>,
  offline: Ref<boolean>,
) {
  const selection = shallowRef<HubSelection | null>(null);
  const report = shallowRef<Report | null>(null);
  const checking = ref(false);
  const elapsed = ref(false);
  let epoch = 0;
  let timer: number | undefined;
  let disposed = false;
  const snapshot = computed(() => report.value?.last_verified);
  const connection = computed(() =>
    offline.value ? "offline" : report.value?.connection,
  );
  const live = computed(
    () => enabled.value && !checking.value && connection.value === "online",
  );
  const access = computed<Access>(() =>
    live.value
      ? elapsed.value
        ? "expired"
        : (snapshot.value?.access ?? "unknown")
      : "unknown",
  );
  const authorized = computed(() => access.value === "workspace");
  const title = computed(() =>
    checking.value ? "核对中" : (labels[access.value] ?? labels.unknown),
  );
  const checked = computed(() => {
    const at = snapshot.value?.checked_at;
    if (!at) return "";
    return new Date(at * 1000).toLocaleString(language(), {
      month: "numeric",
      day: "numeric",
      hour: "2-digit",
      minute: "2-digit",
      second: "2-digit",
    });
  });
  const note = computed(() => {
    if (offline.value || connection.value === "offline") {
      const last = snapshot.value?.access;
      return last && labels[last]
        ? "当前离线。上次核对为「" + labels[last] + "」，恢复连接后重新核对。"
        : "当前离线，恢复连接后重新核对。";
    }
    if (!enabled.value) return "已暂停核对。恢复后请刷新状态。";
    if (checking.value) return "正在核对这台电脑与 Hub 的连接。";
    if (!selection.value)
      return "请选择要使用的 Hub 项目。首次连接请在本机发起，并到 Hub 核对指纹。";
    if (connection.value && problems[connection.value])
      return problems[connection.value];
    switch (access.value) {
      case "workspace":
        return "现有和未来的活跃项目都可用。换项目、开新对话无需再次授权。";
      case "legacy":
        return "仅原有项目范围和期限有效。在 Hub 开启工作区授权后才会替换旧限制。";
      case "revoked":
        return "请从本机 Client 重新添加设备，并在 Hub 核对新指纹。已完成的操作保留，请另行核实本机进程。";
      case "expired":
        return "授权已到期，请到 Hub 核对设备授权。";
      default:
        return "无法确认工作区授权，请刷新状态。";
    }
  });
  const action = computed(() =>
    live.value && snapshot.value ? conditions[snapshot.value.action] : "",
  );
  const pending = computed(
    () => authorized.value && snapshot.value?.access_pending === true,
  );
  function invalidate() {
    epoch++;
    window.clearTimeout(timer);
    elapsed.value = false;
    checking.value = false;
  }
  function scheduleExpiry() {
    const end = snapshot.value?.expires_at;
    if (!end || !live.value || !["legacy", "workspace"].includes(access.value))
      return;
    const ms = end * 1000 - Date.now();
    if (ms <= 0) elapsed.value = true;
    else timer = window.setTimeout(scheduleExpiry, Math.min(ms, 2147483647));
  }
  async function check() {
    invalidate();
    if (!enabled.value || !selection.value || disposed) return;
    const current = epoch;
    checking.value = true;
    try {
      const data = await invoke<Report>("workspace_access", {
        target: selection.value.target,
      });
      if (current !== epoch) return;
      report.value = data;
    } catch {
      if (current === epoch)
        report.value = { connection: "unavailable", last_verified: null };
    } finally {
      if (current === epoch) {
        checking.value = false;
        scheduleExpiry();
      }
    }
  }
  function select(next: HubSelection | null) {
    if (disposed || !enabled.value) return;
    const previous = selection.value;
    if (
      !previous ||
      !next ||
      previous.origin !== next.origin ||
      previous.target.workspace_id !== next.target.workspace_id ||
      previous.target.device_id !== next.target.device_id ||
      previous.target.project_id !== next.target.project_id ||
      previous.target.agent !== next.target.agent ||
      previous.target.use_device_flag !== next.target.use_device_flag
    ) {
      report.value = null;
    }
    selection.value = next;
    void check();
  }
  watch(
    enabled,
    (active) => {
      invalidate();
      // The picker refreshes the catalog on resume and emits selected or refresh.
      if (active) report.value = null;
    },
    { flush: "sync" },
  );
  onBeforeUnmount(() => {
    disposed = true;
    invalidate();
  });
  return {
    selection,
    connection,
    checking,
    checked,
    authorized,
    title,
    note,
    action,
    pending,
    access,
    check,
    select,
  };
}
