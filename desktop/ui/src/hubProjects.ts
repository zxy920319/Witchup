export interface WorkspaceTarget {
  workspace_id: string;
  device_id: string;
  project_id: string;
  agent: "codex";
  use_device_flag: boolean;
  operation: "board.overview";
}
export interface HubSelection {
  target: WorkspaceTarget;
  origin: string;
  name: string;
  directory?: string;
}
export interface Project extends Omit<WorkspaceTarget, "agent" | "operation"> {
  origin: string;
  name: string | null;
  access_pending: boolean;
  business_access: boolean;
}
export interface Catalog {
  revision: number;
  projects: Project[];
  selected: Project | null;
  folder: {
    path: string;
    binding: { project_id: string; origin: string } | null;
  } | null;
}
export function sameRoute(a: Project, b: Project | null) {
  return (
    !!b &&
    a.project_id === b.project_id &&
    a.device_id === b.device_id &&
    a.workspace_id === b.workspace_id &&
    a.origin === b.origin &&
    a.use_device_flag === b.use_device_flag
  );
}
export function selection(view: Catalog): HubSelection | null {
  if (!view.selected) return null;
  const { name, origin, workspace_id, device_id, project_id, use_device_flag } =
    view.selected;
  const folder = view.folder;
  return {
    name: name || project_id.slice(0, 8),
    origin,
    target: {
      agent: "codex",
      operation: "board.overview",
      workspace_id,
      device_id,
      project_id,
      use_device_flag,
    },
    directory:
      folder?.binding?.project_id === project_id &&
      folder.binding.origin === origin
        ? folder.path
        : undefined,
  };
}
export const problems: Record<string, string> = {
  offline: "连接失败。请检查网络后刷新列表，原目录绑定保留。",
  unavailable: "无法核对项目，请检查连接后刷新列表。",
  client: "未找到受信的 Client，请检查组件版本。仍可使用本机功能。",
  unsupported: "Client 暂不支持此操作，请核对版本。",
  busy: "另一项操作正在进行，请稍后重试。",
  empty: "工作区暂无项目。请先在 Hub 或 Client 创建项目。",
  unconfigured: "本机暂无可核对的项目连接。请先检查 Client 连接。",
  restricted: "当前访问受限。请到 Hub 核对原授权范围。",
  inactive: "凭据失效，请到 Hub 核对是否过期或已撤销。",
  directory: "目录不可用，请重新选择本机目录。",
  changed: "连接或目录绑定已变化，请刷新后重新核对。",
  active: "原项目仍有任务或暂时无法核对，请先确认执行状态。",
  unconfirmed: "未能确认变更结果。请重新选择目录核对，不要重复提交。",
  pending: "项目仍待同步，原目录绑定保留。",
  bound: "此目录已绑定所选项目。",
};
