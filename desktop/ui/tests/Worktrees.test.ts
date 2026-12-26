// @vitest-environment jsdom
import { setLanguage } from "../src/i18n";
import { it, expect, vi, beforeEach, afterEach } from "vitest";
import { mount, flushPromises, enableAutoUnmount } from "@vue/test-utils";
import { invoke } from "@tauri-apps/api/core";
import Worktrees from "../src/Worktrees.vue";
import Report from "../src/Report.vue";
vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
// Each mounted workspace owns a progress poller. Do not leak it into the next test.
enableAutoUnmount(afterEach);
const call = vi.mocked(invoke);
if (typeof HTMLDialogElement !== "undefined") {
  HTMLDialogElement.prototype.showModal = function () {
    this.setAttribute("open", "");
  };
  HTMLDialogElement.prototype.close = function () {
    this.removeAttribute("open");
  };
}
const item = {
  repo: "Project",
  branch: "topic",
  target: "develop",
  head: "abc",
  reason: "含忽略文件",
  pending: true,
  facts: { files: 93, bytes: 1024, types: [["png", 93]] },
};
const data = {
  items: ["a", "b"].map((token) => ({ ...item, path: "D:/" + token, token })),
  rules: [{ id: "p1", path: "D:/keep" }],
  notes: ["已保护"],
  history: [
    {
      repo: "repo",
      path: "D:/removed",
      branch: "feature",
      time: 123,
      bytes: 3145728,
      freed: 0,
      branchDeleted: false,
      branchReason: "仅净差异相同",
    },
  ],
};
let confirmSeq = 0;
function previewFor(values: any) {
  const action = values?.[0] as string;
  const tokens = (values ?? []).slice(1) as string[];
  const [title, confirmLabel] =
    action === "remove"
      ? ["永久删除这个工作树？", "永久删除工作树"]
      : action === "outputs"
        ? ["仅清理构建产物？", "清理构建产物"]
        : action === "discard"
          ? [
              `永久删除这 ${tokens.length} 个目录？`,
              "永久删除所选目录",
            ]
          : [`清理这 ${tokens.length} 个目录？`, "清理所选目录"];
  return {
    id: `preview-${++confirmSeq}`,
    action,
    title,
    confirmLabel,
    message: "完整核对文本",
    items: tokens.map((token) => ({
      path: "D:/" + token,
      branch: "topic",
      target: "develop",
      bytes: 1024,
      files: 93,
    })),
    count: tokens.length,
    totalBytes: tokens.length * 1024,
    lose: "目录和其中的未提交文件",
    keep:
      action === "discard"
        ? ["本地 Git 分支", "远端仓库", "未选中的目录"]
        : action === "clean"
          ? ["远端分支", "待确认项", "受保护目录", "未选中的目录"]
          : ["本地分支", "远端分支", "未选中的目录"],
    recovery: "无法撤销",
    warning: "未提交的改动和本地独有文件无法恢复。",
    expiresInSeconds: 300,
  };
}
beforeEach(() => {
  localStorage.clear();
  confirmSeq = 0;
  call
    .mockReset()
    .mockImplementation(async (_cmd, args) => {
      const action = (args as any)?.action;
      if (action === "models")
        return [
          { id: "local", label: "local", status: "本机", name: "local" },
        ] as any;
      if (action === "confirm_preview") return previewFor((args as any).values);
      if (action === "confirm_cancel") return true as any;
      return data as any;
    });
});
async function screen() {
  const w = mount(Worktrees);
  await flushPromises();
  return {
    w,
    async click(text: string) {
      await w
        .findAll("button")
        .find((b) => b.text().includes(text))!
        .trigger("click");
      await flushPromises();
    },
    async confirm() {
      await w.get(".confirm-actions .danger-solid").trigger("click");
      await flushPromises();
    },
    async cancel() {
      await w.get(".confirm-actions .outline").trigger("click");
      await flushPromises();
    },
  };
}
it("opens independent management while patrol stays disabled", async () => {
  const w = mount(Report, {
    props: { compact: true, enabled: false, size: String },
  });
  expect(
    w.get('[aria-label="Workspace 自动删除"]').attributes("disabled"),
  ).toBeDefined();
  await w.get(".tree-link").trigger("click");
  expect(call).toHaveBeenCalledWith("worktree_manager", {
    action: "window",
    values: [],
  });
});
it("adds manual or selected folders and releases without scanning", async () => {
  const { w, click } = await screen();
  await click("受保护");
  await w.get("form input").setValue("D:/test");
  await w.get("form").trigger("submit");
  await flushPromises();
  expect(call).toHaveBeenLastCalledWith("worktree_manager", {
    action: "protect",
    values: ["D:/test"],
  });
  call.mockResolvedValueOnce("D:/chosen");
  await click("选择文件夹");
  expect((w.get("form input").element as HTMLInputElement).value).toBe(
    "D:/chosen",
  );
  await click("解除保护");
  expect(call).toHaveBeenLastCalledWith("worktree_manager", {
    action: "release",
    values: ["p1"],
  });
});
it("selects a group and sends only identifiers on hold", async () => {
  const { w, click } = await screen();
  expect(w.text()).toContain("png × 93");
  await click("选择此组");
  expect(w.text()).toContain("已选 2 项");
  await click("本次先保留");
  expect(call).toHaveBeenLastCalledWith("worktree_manager", {
    action: "hold",
    values: ["a", "b"],
  });
  await click("选择此组");
  await click("保护所选");
  expect(call).toHaveBeenLastCalledWith("worktree_manager", {
    action: "protect",
    values: ["D:/a", "D:/b"],
  });
});
it("renders advice inside the active record, as text, with no navigation aside", async () => {
  const { w } = await screen();
  expect(w.find("aside").exists()).toBe(false);
  expect(w.get(".ai-advice").text()).toContain("仅为建议");
  call.mockResolvedValueOnce({
    model: "local",
    answer: {
      decision: "<b>模型</b>",
      limits: "风险",
      evidence: "图片",
      next: "先核对",
    },
  });
  await w.get(".ask-action").trigger("click");
  await flushPromises();
  expect(w.get(".ai-advice").text()).toContain("<b>模型</b>");
  expect(w.get(".ai-advice").text()).toContain("这是模型建议，不是核验结论");
  expect(w.get(".ai-advice").text()).toContain("目录仍然保留");
  expect(call).toHaveBeenLastCalledWith("worktree_manager", {
    action: "ask",
    model: "local",
    values: ["a"],
  });
  await w.findAll(".item-open")[1].trigger("click");
  call.mockRejectedValueOnce("模型不可用");
  await w.get(".ask-action").trigger("click");
  await flushPromises();
  expect(w.get('[role="alert"]').text()).toContain("不可用");
  expect(w.findAll(".queue-item")).toHaveLength(2);
});
it("shows retained branch, reasons and volume delta", async () => {
  const { w, click } = await screen();
  await click("回收记录");
  for (const t of ["已保留本地分支", "仅净差异相同", "3.0 MiB", "+0 B"])
    expect(w.text()).toContain(t);
});

it("reviews a 90-tree batch without 90 dialogs", async () => {
  const items = Array.from({ length: 90 }, (_, n) => ({
    ...item,
    path: "D:/batch/" + n,
    token: String(n),
    facts: {
      ...item.facts,
      local: 93,
      localBytes: 1024,
      localTypes: { png: 93 },
    },
  }));
  call.mockResolvedValueOnce({ ...data, items });
  const { w, click } = await screen();
  expect(w.text()).toContain("未跟踪（含忽略文件）");
  await click("选择此组");
  await click("保护所选");
  expect(
    call.mock.calls.filter(([, a]) => (a as any)?.action !== "models"),
  ).toHaveLength(2);
  expect(call).toHaveBeenLastCalledWith("worktree_manager", {
    action: "protect",
    values: items.map((r) => r.path),
  });
});

it("selects a saved folder before adding protection", async () => {
  call.mockResolvedValueOnce({ ...data, folders: ["D:/saved"] });
  const { w, click } = await screen();
  await click("受保护");
  await w.get(".filter").setValue("sav");
  await w.get(".folder button").trigger("click");
  expect(call).toHaveBeenLastCalledWith("worktree_manager", {
    action: "protect",
    values: ["D:/saved"],
  });
});
it("counts only verified eligible rows, separates pending operations and skips", async () => {
  call.mockResolvedValueOnce({
    ...data,
    items: [
      { ...data.items[0], pending: false, eligible: true },
      data.items[1],
    ],
    history: [{ ...data.history[0], pending: true }],
    summary: {
      time: 1000,
      roots: 64,
      skipped: 0,
      repos: 12,
      removed: 0,
      execute: false,
    },
  });
  const { w, click } = await screen();
  expect(w.get(".overview").text()).toContain("1.0 KiB");
  expect(w.get(".overview").text()).toContain("1 项需要你确认");
  await click("查看全部目录");
  expect(w.text()).toContain("已保护");
  await click("回收记录");
  expect(w.text()).toContain("结果待核对");
  expect(w.findAll("article")).toHaveLength(0);
});
it("scopes AI analysis to the active directory instead of sending the whole group", async () => {
  const { w, click } = await screen();
  call.mockResolvedValueOnce({
    model: "local",
    answer: {
      decision: "建议核查",
      limits: "未知",
      evidence: "图片",
      next: "保留",
    },
  });
  await click("AI 帮我判断");
  expect(call).toHaveBeenLastCalledWith("worktree_manager", {
    action: "ask",
    model: "local",
    values: ["a"],
  });
  expect(w.get(".ai-advice").text()).toContain("建议核查");
  expect(w.findAll(".queue-item")).toHaveLength(2);
});
it("batch protects selected saved directories", async () => {
  call.mockResolvedValueOnce({ ...data, folders: ["D:/a", "D:/b", "D:/c"] });
  const { w, click } = await screen();
  await click("受保护");
  const boxes = w.findAll(".folder input");
  await boxes[0].setValue(true);
  await boxes[1].setValue(true);
  await click("保护所选");
  expect(call).toHaveBeenLastCalledWith("worktree_manager", {
    action: "protect",
    values: ["D:/a", "D:/b"],
  });
});

it("keeps artifact cleanup separate from confirmed worktree removal", async () => {
  call.mockResolvedValueOnce({
    ...data,
    items: [{ ...data.items[0], outputs: ["target"] }],
  });
  const { w, click, confirm, cancel } = await screen();
  await click("永久删除…");
  expect(call).toHaveBeenLastCalledWith("worktree_manager", {
    action: "confirm_preview",
    values: ["remove", "a"],
  });
  expect(w.get(".confirm-dialog").text()).toContain("永久删除这个工作树？");
  expect(w.get(".confirm-dialog").text()).toContain("将保留");
  expect(w.get(".confirm-dialog").text()).toContain("无法撤销");
  expect(w.get(".confirm-dialog").element.hasAttribute("open")).toBe(true);
  expect(
    call.mock.calls.some(
      ([, args]) => (args as any)?.action === "confirm_commit",
    ),
  ).toBe(false);
  await cancel();
  expect(w.find(".confirm-dialog").exists()).toBe(false);
  expect(w.get(".notice-toast").text()).toContain("已取消");
  expect(call).toHaveBeenLastCalledWith("worktree_manager", {
    action: "confirm_cancel",
    values: ["preview-1"],
  });
  expect(
    call.mock.calls.some(
      ([, args]) => (args as any)?.action === "confirm_commit",
    ),
  ).toBe(false);

  await click("仅清理构建产物");
  expect(call).toHaveBeenLastCalledWith("worktree_manager", {
    action: "confirm_preview",
    values: ["outputs", "a"],
  });
  await confirm();
  expect(call).toHaveBeenLastCalledWith("worktree_manager", {
    action: "confirm_commit",
    values: ["preview-2"],
  });
  expect(w.text()).toContain("已清理构建产物；工作树和分支保留。");
});

it("uses the chosen installed model and never sends it to a deletion action", async () => {
  call.mockResolvedValueOnce(data).mockResolvedValueOnce([
    { id: "local-a", label: "Ollama", status: "本机" },
    { id: "local-b", label: "Codex · OpenAI", status: "确认后发送给 OpenAI" },
  ]);
  const { w, click } = await screen();
  expect(w.get(".ai-advice").text()).toContain("AI 参考");
  await w.get("select").setValue("local-b");
  expect(w.text()).toContain("确认后发送给 OpenAI");
  call.mockResolvedValueOnce({
    model: "local-b",
    answer: {
      decision: "检查",
      limits: "未知",
      evidence: "项目",
      next: "保留",
    },
  });
  await click("AI 帮我判断");
  expect(call).toHaveBeenLastCalledWith("worktree_manager", {
    action: "ask",
    model: "local-b",
    values: ["a"],
  });
  await click("保护此目录");
  expect(call).toHaveBeenLastCalledWith("worktree_manager", {
    action: "protect",
    values: ["D:/a"],
  });
  localStorage.clear();
});

it("cleans only selected eligible tokens while automatic cleanup is off", async () => {
  const items = [
    { ...data.items[0], pending: false, eligible: true },
    { ...data.items[1], pending: false, eligible: true, kind: "开发工具缓存" },
    { ...data.items[0], token: "manual", path: "D:/manual" },
  ];
  call.mockResolvedValueOnce({ ...data, items, enabled: false });
  const { w, click, cancel } = await screen();
  expect(w.text()).toContain("预计可释放");
  await click("可以清理");
  expect(w.text()).toContain("已选 0 项");
  expect(w.get(".cleanbar button").attributes("disabled")).toBeDefined();
  await w.get('[aria-label="全选可清理目录"]').setValue(true);
  expect(w.text()).toContain("已选 2 项");
  expect(w.text()).not.toContain("AI 参考");
  await w.get('[aria-label="选择全部开发缓存"]').setValue(false);
  await click("核对清理范围");
  expect(call).toHaveBeenLastCalledWith("worktree_manager", {
    action: "confirm_preview",
    values: ["clean", "a"],
  });
  expect(w.get(".confirm-dialog").text()).toContain("清理这 1 个目录？");
  expect(w.get(".confirm-dialog").text()).toContain("清理所选目录");
  await cancel();
  expect(w.text()).toContain("已取消");
  await click("需要你确认");
  expect(w.text()).toContain("AI 参考");
  expect(w.findAll(".queue-item")).toHaveLength(1);
  w.unmount();
});
it("reports completed batches and skips without counting failures or expired bytes", async () => {
  const record = {
    ...data.history[0],
    task: "new",
    time: Math.floor(Date.now() / 1000),
    manual: true,
  };
  call.mockResolvedValueOnce({
    ...data,
    items: [],
    enabled: true,
    history: [
      record,
      { ...record, skipped: true, reason: "目录变化" },
      { ...record, pending: true, reconciliation: "Git 登记已移除，目录仍有残留" },
      ...data.history,
    ],
  });
  const { w, click } = await screen();
  expect(w.get(".overview").text()).toContain("近 30 天已回收");
  expect(w.get(".overview").text()).toContain("3.0 MiB");
  await click("回收记录");
  expect(w.text()).toContain("手动清理");
  expect(w.text()).toContain("1 个跳过");
  expect(w.text()).toContain("Git 登记已移除，目录仍有残留");
  expect(w.text()).toContain("目录变化");
  expect(w.findAll(".batch")).toHaveLength(2);
  w.unmount();
});
it("opens an in-app confirmation for pending batches and commits only after approval", async () => {
  const { w, click, confirm } = await screen();
  await click("选择此组");
  await click("永久删除所选…");
  expect(call).toHaveBeenLastCalledWith("worktree_manager", {
    action: "confirm_preview",
    values: ["discard", "a", "b"],
  });
  expect(w.get(".confirm-dialog").text()).toContain("永久删除这 2 个目录？");
  expect(w.get(".confirm-dialog").text()).toContain("本地 Git 分支");
  expect(
    call.mock.calls.some(
      ([, args]) => (args as any)?.action === "confirm_commit",
    ),
  ).toBe(false);
  call.mockResolvedValueOnce({
    ...data,
    outcome: { removed: 2, bytes: 2048, skips: [] },
  });
  await confirm();
  expect(call).toHaveBeenLastCalledWith("worktree_manager", {
    action: "confirm_commit",
    values: ["preview-1"],
  });
  expect(w.text()).toContain("已清理 2 个目录");
  expect(w.find(".confirm-dialog").exists()).toBe(false);
  w.unmount();
});

it("keeps a failed confirmation open with its error and refreshes the list", async () => {
  const { w, click, confirm } = await screen();
  await click("永久删除…");
  call.mockRejectedValueOnce("目录内容或状态已变化，请关闭后重新核对。");
  await confirm();
  expect(w.get(".confirm-dialog").text()).toContain("内容或状态已变化");
  expect(w.get(".confirm-dialog").text()).toContain("关闭");
  expect(w.find(".confirm-actions .danger-solid").exists()).toBe(false);
  expect(
    call.mock.calls.filter(([, args]) => (args as any)?.action === "read")
      .length,
  ).toBe(2);
  expect(w.find(".notice-toast").exists()).toBe(false);
  await w.get(".confirm-actions .outline").trigger("click");
  await flushPromises();
  expect(w.find(".confirm-dialog").exists()).toBe(false);
  w.unmount();
});

it("does not include existing cleanup in the default enable action", async () => {
  call.mockResolvedValue({ enabled: false, tokens: ["x"], bytes: 42 });
  const w = mount(Report, {
    props: { compact: true, enabled: true, size: String },
  });
  await flushPromises();
  await w.get('[aria-label="Workspace 自动删除"]').trigger("click");
  await flushPromises();
  expect(
    (w.get(".enable-preview input").element as HTMLInputElement).checked,
  ).toBe(false);
  call.mockResolvedValueOnce({ enabled: true });
  await w.get(".enable-preview button:last-child").trigger("click");
  await flushPromises();
  expect(call).toHaveBeenLastCalledWith("worktree_patrol", {
    action: "enable",
  });
  expect(call.mock.calls.some(([, v]) => (v as any).action === "clean")).toBe(
    false,
  );
  w.unmount();
});

it("keeps the overview meaning stable when automatic cleanup is enabled", async () => {
  call.mockResolvedValueOnce({
    ...data,
    enabled: true,
    history: [
      {
        ...data.history[0],
        manual: true,
        time: Math.floor(Date.now() / 1000),
      },
    ],
  });
  const { w } = await screen();
  const overview = w.get(".overview").text();
  expect(overview).toContain("2 项需要你确认");
  expect(overview).toContain("可以清理 · 0 项");
  expect(overview).toContain("已开启");
  expect(overview).toContain("近 30 天已回收 1 个");
  w.unmount();
});

it("keeps result feedback visible when moving to another tab", async () => {
  const { w, click, cancel } = await screen();
  await click("永久删除…");
  await cancel();
  expect(w.get(".notice-toast").text()).toContain("已取消");
  await click("可以清理");
  expect(w.get(".notice-toast").text()).toContain("已取消");
  await w.get(".notice-toast button").trigger("click");
  expect(w.find(".notice-toast").exists()).toBe(false);
  w.unmount();
});

it("folds complete evidence until the user asks to see it", async () => {
  const { w } = await screen();
  const evidence = w.get("details.evidence");
  expect(evidence.attributes("open")).toBeUndefined();
  expect(evidence.text()).toContain("png × 93");
  expect(w.get(".detail").text()).toContain("还有被 Git 忽略的本地文件");
  expect(w.text()).not.toContain("工作树在常用目录之外");
  w.unmount();
});

it("uses the same size basis in the queue, detail and selection bar", async () => {
  call.mockResolvedValueOnce({
    ...data,
    items: [
      {
        ...item,
        path: "D:/big",
        token: "big",
        size: { bytes: 2048, partial: false },
        facts: { ...item.facts, bytes: 4096 },
      },
    ],
  });
  const { w } = await screen();
  expect(w.get(".queue-item").text()).toContain("2.0 KiB");
  expect(w.get(".detail").text()).toContain("2.0 KiB");
  await w.get(".queue-item input").setValue(true);
  await flushPromises();
  expect(w.get(".selection-bar").text()).toContain("2.0 KiB");
  expect(w.get(".selection-bar").text()).not.toContain("4.0 KiB");
  w.unmount();
});

it("keeps other views reachable while an inline AI answer is pending", async () => {
  let settle: ((value: unknown) => void) | undefined;
  const pending = new Promise((resolve) => {
    settle = resolve;
  });
  call.mockImplementation(async (_cmd, args) => {
    const action = (args as any)?.action;
    if (action === "models")
      return [{ id: "local", label: "local", status: "本机", name: "local" }];
    if (action === "ask") return pending;
    return data;
  });
  const w = mount(Worktrees);
  await flushPromises();
  await w.get(".ask-action").trigger("click");
  await Promise.resolve();
  expect(w.get(".ai-advice").text()).toContain("正在分析此目录");
  const cleanTab = w
    .findAll(".tab-btn")
    .find((b) => b.text().includes("可以清理"))!;
  expect(cleanTab.attributes("disabled")).toBeUndefined();
  await cleanTab.trigger("click");
  expect(w.find(".queue-item").exists()).toBe(false);
  expect(w.get('[aria-label="Workspace 视图"]').text()).toContain("可以清理");
  settle?.({
    model: "local",
    answer: {
      decision: "建议核查",
      limits: "未知",
      evidence: "图片",
      next: "保留",
    },
  });
  await flushPromises();
  w.unmount();
});

it("confirms deletion without adding a repository Star ask to the result", async () => {
  const { w, click, confirm, cancel } = await screen();
  await click("永久删除…");
  await cancel();
  expect(w.text()).toContain("已取消，未删除任何文件。");
  await click("永久删除…");
  await confirm();
  expect(call).toHaveBeenLastCalledWith("worktree_manager", {
    action: "confirm_commit",
    values: ["preview-2"],
  });
  expect(w.text()).toContain("已永久删除所选目录；分支和远端仓库仍然保留。");
  expect(w.find(".star-note").exists()).toBe(false);
  expect(localStorage.getItem("workspace-star-offered")).toBeNull();
  w.unmount();
});
it("keeps batch deletion feedback local and never asks for a repository Star", async () => {
  const { w, click, confirm } = await screen();
  await click("选择此组");
  await click("永久删除所选…");
  call.mockResolvedValueOnce({
    ...data,
    outcome: { removed: 1, bytes: 42, skips: [] },
  });
  await confirm();
  expect(w.text()).toContain("已清理 1 个目录");
  expect(w.find(".star-note").exists()).toBe(false);
  w.unmount();
});

it("renews only the expired preview and never repeats a destructive command", async () => {
  const { w, click, confirm } = await screen();
  await click("永久删除…");
  call.mockRejectedValueOnce("确认已过期，请关闭后重新核对。");
  await confirm();
  expect(w.find(".confirm-body .confirm-error").exists()).toBe(false);
  expect(w.get(".confirm-footer [role=alert]").text()).toContain("未执行");
  await click("重新核对");
  const actions = call.mock.calls.map(([, a]) => (a as any)?.action);
  expect(actions.filter(a => a === "confirm_preview")).toHaveLength(2);
  expect(actions.filter(a => a === "confirm_commit")).toHaveLength(1);
  expect(w.find(".confirm-actions .danger-solid").exists()).toBe(true);
  w.unmount();
});

it("offers read-only history when the outcome is uncertain", async () => {
  const { w, click, confirm } = await screen();
  await click("永久删除…");
  call.mockRejectedValueOnce("请求超时");
  await confirm();
  await click("核对记录");
  expect(w.find(".confirm-dialog").exists()).toBe(false);
  expect(call.mock.calls.filter(([,a]) => (a as any)?.action === "confirm_commit")).toHaveLength(1);
  w.unmount();
});

it("retains only deliberate selections that are still eligible after a scan", async () => {
  const [a, b] = data.items.map(item => ({ ...item, pending: false, eligible: true }));
  call.mockResolvedValueOnce({ ...data, items: [a] });
  const { w, click } = await screen();
  await w.get(".cleanbar input").setValue(true);
  call.mockResolvedValueOnce({ ...data, items: [a, b] });
  await click("重新扫描");
  expect(w.get(".cleanbar").text()).toContain("已选 1 项");
  call.mockResolvedValueOnce({ ...data, items: [b] });
  await click("重新扫描");
  expect(w.get(".cleanbar").text()).toContain("已选 0 项");
  expect(w.get(".cleanbar button").attributes("disabled")).toBeDefined();
  w.unmount();
});

it("selects verified moved caches directly and hides unavailable rows", async () => {
  const cache = {
    ...item, cache: true, pending: false, kind: "Rust 构建缓存",
    branch: "Rust 增量缓存", moved: true, reason: "已核对迁移前的 Git 索引", eligible: true,
    token: "rust", path: "D:/example/target/debug/incremental",
    facts: { files: 9, bytes: 10485760, singleBytes: 5242880, estimate: 3145728,
      retained: 4, shared: 2, idleUnits: 3, busyUnits: 1, types: [] },
  };
  const broken = { ...cache, token: "broken", eligible: false,
    path: "D:/old/target/debug/build", reason: "Git 工作树仍指向旧路径，仅盘点缓存" };
  call.mockResolvedValueOnce({ ...data, items: [cache, broken] });
  const { w, click } = await screen();
  expect(w.text()).toContain("已选 0 项");
  expect(w.text()).not.toContain("Git 工作树仍指向旧路径");
  expect(w.text()).toContain("已核对迁移前的 Git 索引");
  expect(w.text()).toContain("逻辑大小 10.0 MiB");
  expect(w.text()).toContain("单链接占用 5.0 MiB");
  expect(w.text()).toContain("闲置单元 3 个");
  expect(w.text()).toContain("占用中 1 个，已跳过");
  expect(w.text()).toContain("无需等满 24 小时");
  expect(w.text()).toContain("共享链接 2 项");
  expect(w.text()).toContain("预计释放 3.0 MiB");
  expect(w.find('[aria-label="D:/old/target/debug/build"]').exists()).toBe(false);
  await w.get('[aria-label="全选可清理目录"]').setValue(true);
  expect(w.text()).toContain("已选 1 项 · 3.0 MiB");
  await click("核对清理范围");
  expect(call).toHaveBeenLastCalledWith("worktree_manager", {
    action: "confirm_preview", values: ["clean", "rust"],
  });
  expect(call.mock.calls.some(([, a]) => ["ask","models"].includes((a as any)?.action))).toBe(false);
  w.unmount();
});

it("keeps estimates separate from measured free-space changes", async () => {
  const history = [
    { ...data.history[0], estimate: 2097152, freed: -1024 },
    { ...data.history[0], path: "D:/unknown", estimate: 1024, freed: null },
  ];
  call.mockResolvedValueOnce({ ...data, history, items: [] });
  const { w, click } = await screen();
  await click("回收记录");
  expect(w.text()).toContain("预计释放 2.0 MiB");
  expect(w.text()).toContain("−1.0 KiB");
  expect(w.text()).toContain("未测量");
  w.unmount();
});

it("shows local trials and saves a report-only project budget by default", async () => {
  const b = { id: "repo", repo: "D:/repo", present: true, bytes: 8192, free: 12345, trial: [8192, 4096, 0] };
  call.mockResolvedValueOnce({ ...data, items: [], budgets: [b] });
  const { w } = await screen();
  expect(w.text()).toContain("72 小时 · 4.0 KiB");
  expect(w.get(".cache-budget input[type=checkbox]").element).toHaveProperty("checked", false);
  call.mockResolvedValueOnce({ ...data, items: [], budgets: [b] });
  await w.get(".cache-budget form").trigger("submit");
  expect(call).toHaveBeenLastCalledWith("worktree_manager", {
    action: "budget", values: ["repo", JSON.stringify({ hours: 72, cap: 10737418240, reserve: 0, automatic: false })],
  });
  w.unmount();
});

it("returns from the overview to the indexed checkout's project without sampling resources", async () => {
  const project = (id: string) => ({
    id, repo: "D:/" + id, time: 111, trees: [{ path: "D:/" + id, state: "主仓库", aliases: [] }],
    types: {}, versions: 0, bytes: 1024, estimate: 0, sharedTotal: 0,
  });
  call.mockResolvedValueOnce({ ...data, items: [], projects: [project("first"), project("second")] });
  const w = mount(Worktrees);
  await w.vm.reveal("D:\\second");
  await flushPromises();
  expect((w.get('[aria-label="查看项目"]').element as HTMLSelectElement).value).toBe("second");
  expect(call.mock.calls.map(([, args]: any) => args.action)).toEqual(["read"]);
  w.unmount();
});

it("keeps project resource queries read-only and ignores a late sample from the previous project",async()=>{
  const project=(id:string)=>({id,repo:"D:/"+id,time:111,common:id+"/.git",trees:[],types:{},versions:0,bytes:1024,estimate:512,sharedTotal:0});
  call.mockResolvedValueOnce({...data,items:[],projects:[project("first"),project("second")]});
  const {w,click}=await screen();
  await click("项目与资源");
  expect(w.text()).toContain("未知");
  let reply!:(v:any)=>void;
  call.mockReturnValueOnce(new Promise(resolve=>{reply=resolve}));
  await click("刷新资源");
  await w.get('[aria-label="查看项目"]').setValue("second");
  call.mockResolvedValueOnce({project:"second",scan:111,time:123,unknown:1,processes:[{pid:42,birth:"3",name:"active.exe",owners:["second"],memory:2048,gpu:null,vram:null,ports:[1234]}],portsComplete:true,containers:[]});
  await click("刷新资源");
  reply({project:"first",scan:111,time:222,unknown:1,processes:[]});
  await flushPromises();
  expect(w.text()).toContain("active.exe");
  expect(w.text()).toContain("1234");
  expect(w.text()).toContain("采样已过期");
  expect(w.get(".insights section table tbody").text()).toContain("未知");
  expect(call.mock.calls.map(([,v])=>(v as any).action)).toEqual(["read","sample_project","sample_project"]);
  expect(w.get(".insights input[type=checkbox]").element).toHaveProperty("checked",false);
  w.unmount();
});

it("separates logical archive cost, shared allocation and cleanup estimates by volume", async () => {
  const cat = { files: 2, logical: 8192, allocated: 4096, shared: 4096, example: "D:/disk.vhdx" };
  const volumes = [{ ...cat, drive: "D:", estimate: 0, categories: { "虚拟磁盘 · 单独审查": cat } }];
  call.mockResolvedValueOnce({ ...data, items: [], storage: { partial: true, time: 123, volumes } });
  const { w, click } = await screen();
  await click("可以清理");
  const block = w.get(".storage-review");
  expect(block.text()).toContain("实际占用 4.0 KiB");
  expect(block.text()).toContain("预计可释放 0 B");
  expect(block.text()).toContain("未压缩内容估算还需 8.0 KiB");
  expect(block.text()).toContain("统计不完整");
  expect(block.find("input").exists()).toBe(false);
  w.unmount();
});

it("separates stale registrations and external checkouts from local bulk selection", async () => {
  const local = { ...item, eligible: true, pending: false, token: "local", path: "D:/local" };
  const external = { ...local, external: true, token: "external", path: "E:/outside" };
  const stale = { ...item, registration: true, reason: "失效登记", pending: false, token: "stale", path: "E:/gone" };
  call.mockResolvedValueOnce({ ...data, items: [local, external, stale] });
  const { w, click } = await screen();
  await click("可以清理");
  expect(w.text()).toContain("失效登记预览 · 1 条");
  await w.get('[aria-label="全选可清理目录"]').setValue(true);
  expect(w.get('[aria-label="D:/local"]').element).toHaveProperty("checked", true);
  expect(w.get('[aria-label="E:/outside"]').element).toHaveProperty("checked", false);
  expect(w.find('[aria-label="E:/gone"]').exists()).toBe(false);
  await w.get('[aria-label="E:/outside"]').setValue(true);
  expect(w.text()).toContain("已选 2 项");
  w.unmount();
});

it("shows measured drive changes without counting interrupted operations as released", async () => {
  const log = { ...data.history[0], task: "batch", drive: "D:", freeBefore: 1024, freeAfter: 2048,
    pathAfter: false, registeredBefore: true, registeredAfter: false };
  call.mockResolvedValueOnce({ ...data, items: [], history: [
    { ...log, path: "E:/failed", drive: "E:", failed: true, pending: true, reason: "清理中断", freeAfter: null },
    log, { ...log, path: "D:/skip", skipped: true, reason: "文件已变化" }
  ] });
  const { w, click } = await screen();
  await click("回收记录");
  expect(w.text()).toContain("D: 可用空间 1.0 KiB → 2.0 KiB");
  expect(w.text()).toContain("E: · 未测量");
  expect(w.text()).toContain("1 个失败");
  expect(w.text()).toContain("1 个已清理");
  expect(w.text()).toContain("Git 登记已移除");
  w.unmount();
});

it("switches the open removal preview and cancels the original intent", async () => {
  const { w, click, cancel } = await screen();
  try {
    await click("永久删除…");
    setLanguage("en-US");
    await flushPromises();
    const dialog = w.get(".confirm-dialog").text();
    for (const label of ["Permanently delete this worktree?", "Cannot be undone", "local-only files cannot be recovered", "D:/a", "topic"])
      expect(dialog).toContain(label);
    await cancel();
    expect(call).toHaveBeenLastCalledWith("worktree_manager", { action: "confirm_cancel", values: ["preview-1"] });
    expect(call.mock.calls.some(([, a]) => (a as any)?.action === "confirm_commit")).toBe(false);
  } finally { w.unmount(); setLanguage("zh-CN"); }
});
