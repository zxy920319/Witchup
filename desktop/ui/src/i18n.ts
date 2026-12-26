import { computed, readonly, ref } from "vue";

export const languageKey = "wumode.deck.language";
type Locale = "zh-CN" | "en-US";
const current = ref<Locale>("zh-CN");
export const locale = readonly(current);
export const saveFailed = ref(false);

function applyLanguage(value: string | null) {
  current.value = value === "en-US" ? value : "zh-CN";
  document.documentElement.lang = current.value;
}

export function setLanguage(value: Locale) {
  applyLanguage(value);
  try {
    localStorage.setItem(languageKey, current.value);
    saveFailed.value = false;
  } catch {
    saveFailed.value = true;
  }
}

// Both Tauri windows use the same origin. Never echo another window's write.
export function syncLanguage() {
  function read() {
    try {
      applyLanguage(localStorage.getItem(languageKey));
      saveFailed.value = false;
    } catch {
      applyLanguage(null);
    }
  }
  function changed(event: StorageEvent) {
    if (event.key === languageKey || event.key === null) read();
  }
  window.addEventListener("storage", changed);
  read();
  return () => window.removeEventListener("storage", changed);
}

const zh = {
  skip: "跳到主内容",
  nav: "主导航",
  storage: "本机存储",
  files: "文件盘点",
  monitor: "系统监控",
  stop: "停止系统监控",
  retryStop: "重试停止监控",
  cleanup: "清理与恢复",
  protection: "保护清单",
  history: "扫描历史",
  processes: "本机进程",
  reports: "巡检与报告",
  alert: "空间提醒",
  tools: "任务与设置",
  openWorkspace: "在独立窗口打开工作区总览",
  workspace: "工作区总览",
  tasks: "任务中心",
  settings: "设置",
  computer: "这台电脑",
  paused: "已暂停",
  pending: "待检查",
  ready: "Hub 已连接 · 可接收",
  notReady: "Hub 已连接 · 接收未就绪",
  offline: "未连接",
  actions: "辅助操作",
  inbox: "需处理",
  keys: "快捷键",
  quit: "退出",
  quitSuffix: " WuMode / Quit",
  quitTitle: "退出 WuMode",
  general: "通用",
  models: "AI 与模型",
  devices: "设备连接",
  advanced: "高级",
  addAI: "添加 AI",
  refreshState: "刷新状态",
  closeSettings: "关闭设置",
  categories: "设置类别",
  language: "界面语言",
  notSaved: "语言仅在当前窗口生效，无法保存偏好。",
  startup: "启动方式",
  background: "后台活动",
  keepTray: "关闭窗口后保留在系统托盘",
  pausedTasks: "已暂停新任务",
  running: "后台运行",
  scanning: "正在盘点",
  noScan: "无扫描",
  checkActivity: "活动待核对",
  monitorOn: "监控已开启",
  monitorOff: "未开启本机监控",
  checkMonitor: "监控待核对",
  trayError: "无法打开菜单，请右键点击系统托盘中的 WuMode 图标。",
  openTray: "打开托盘菜单",
  active: "正在进行的本机活动",
  scanFiles: "正在盘点文件",
  hashing: "正在核对文件内容",
  metadata: "仅读取文件信息",
  keepRecords: "取消后保留已有记录",
  cancelScan: "取消扫描",
  monitoring: "正在监控本机资源",
  counters: "基础计数",
  services: " · 服务和监听端口",
  performance: " · GPU 和磁盘性能",
  retention: "历史仅在本机保留 24 小时",
  stopMonitor: "停止监控",
  scope: "项目范围",
  allProjects: "全部项目",
  reload: "刷新已连接来源",
  manage: "空间管理",
  workspaceNav: "工作区",
  recent: "最近变化",
  sessions: "AI 会话",
  pulls: "开放 PR",
  trees: "工作树",
  journal: "工作记录",
  since: "上次查看后",
  today: "今天",
  week: "近 7 天",
  month: "近 30 天",
  back: "返回",
  refresh: "刷新",
  backJournal: "返回工作记录",
  manageTitle: "工作区管理",
  overview: "工作总览",
  rescan: "重新扫描",
  star: "在浏览器打开 WuMode 项目，点星需在 GitHub 上操作",
  browserError: "无法打开浏览器，请重试。",
};
const en: typeof zh = {
  skip: "Skip to content",
  nav: "Main navigation",
  storage: "Local storage",
  files: "File inventory",
  monitor: "System monitor",
  stop: "Stop monitoring",
  retryStop: "Retry stop",
  cleanup: "Clean up & restore",
  protection: "Protected items",
  history: "Scan history",
  processes: "Processes",
  reports: "Checks & reports",
  alert: "Storage alert",
  tools: "Tasks & settings",
  openWorkspace: "Open workspace in a separate window",
  workspace: "Workspace",
  tasks: "Tasks",
  settings: "Settings",
  computer: "This PC",
  paused: "Paused",
  pending: "Not checked",
  ready: "Hub online · Ready",
  notReady: "Hub online · Not ready",
  offline: "Disconnected",
  actions: "Quick actions",
  inbox: "Inbox",
  keys: "Shortcuts",
  quit: "Quit",
  quitSuffix: " WuMode",
  quitTitle: "Quit WuMode",
  general: "General",
  models: "AI & models",
  devices: "Devices",
  advanced: "Advanced",
  addAI: "Add AI",
  refreshState: "Refresh status",
  closeSettings: "Close settings",
  categories: "Settings categories",
  language: "Language",
  notSaved: "Could not save your language. It applies to this window only.",
  startup: "Startup",
  background: "Background activity",
  keepTray: "Keep WuMode in the system tray when the window closes",
  pausedTasks: "New tasks paused",
  running: "Running in the background",
  scanning: "Scanning",
  noScan: "No scan running",
  checkActivity: "Activity unknown",
  monitorOn: "Monitoring on",
  monitorOff: "Monitoring off",
  checkMonitor: "Monitoring status unknown",
  trayError: "Could not open the menu. Right-click WuMode in the system tray.",
  openTray: "Open tray menu",
  active: "Current activity",
  scanFiles: "Scanning files",
  hashing: "Checking file contents",
  metadata: "Reading file metadata only",
  keepRecords: "Existing records are kept if you cancel",
  cancelScan: "Cancel scan",
  monitoring: "Monitoring local resources",
  counters: "Basic metrics",
  services: " · Services and listening ports",
  performance: " · GPU and disk performance",
  retention: "History is stored locally for 24 hours",
  stopMonitor: "Stop monitoring",
  scope: "Project scope",
  allProjects: "All projects",
  reload: "Refresh connected sources",
  manage: "Manage storage",
  workspaceNav: "Workspace",
  recent: "Recent changes",
  sessions: "AI sessions",
  pulls: "Open PRs",
  trees: "Worktrees",
  journal: "Activity",
  since: "Since last visit",
  today: "Today",
  week: "Last 7 days",
  month: "Last 30 days",
  back: "Back to ",
  refresh: "Refresh ",
  backJournal: "Back to activity",
  manageTitle: "Manage workspace",
  overview: "Overview",
  rescan: "Rescan",
  star: "Open WuMode in your browser to star it on GitHub",
  browserError: "Could not open your browser. Try again.",
};
export const ui = computed(() => current.value === "en-US" ? en : zh);
