// @vitest-environment jsdom
import { beforeEach, expect, it, vi } from "vitest";
import { mount, flushPromises } from "@vue/test-utils";
import { createPinia, setActivePinia } from "pinia";
import {useDevelopment} from "../src/development";
import App from "../src/App.vue";
import { setLanguage } from "../src/i18n";
import { useInventory } from "../src/inventory";

const mock = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({
  Channel: class {},
  invoke: (...args: unknown[]) =>
    args[0] === "space_map" ? Promise.resolve([]) : args[0] === "discover" ? Promise.resolve({groups:[],omitted:0}) : args[0] === "assistant_connection" ? Promise.resolve(null) : args[0] === "list_disks" ? Promise.resolve([]) : mock(...args),
}));
const init = {
  ready: true,
  sequence: 1,
  busy: false,
  paused: false,
  failure: false,
  progress: null,
};
const summary = {
  id: 1,
  files: 1,
  status: "complete",
  started: 1,
  bytes: 1024,
  allocated: null,
  links: 0,
  errors: 0,
  offline: 0,
  excluded: 2,
};
const row = {
  path: "demo.txt",
  bytes: 1024,
  allocated: null,
  category: "other",
  duplicate: false,
};
it("retries failed history and results without a new job or sequence", async () => {
  const store = useInventory();
  mock
    .mockResolvedValueOnce(init)
    .mockRejectedValueOnce("history unavailable")
    .mockResolvedValueOnce(init)
    .mockResolvedValueOnce([summary])
    .mockRejectedValueOnce("page unavailable")
    .mockResolvedValueOnce(init)
    .mockResolvedValueOnce([row])
    .mockResolvedValueOnce(init);
  await store.refresh();
  expect(store.error).toBe("history unavailable");
  await store.refresh();
  expect(store.error).toBe("page unavailable");
  await store.refresh();
  await store.refresh();
  expect(store.files).toEqual([row]);
  expect(store.error).toBe("");
  expect(mock.mock.calls.map(([cmd]) => cmd)).toEqual([
    "snapshot",
    "scans",
    "snapshot",
    "scans",
    "results",
    "snapshot",
    "results",
    "snapshot",
  ]);
});
it("keeps the metric, range and file filter through a round trip, with one active grant", async () => {
  const scroll = vi.spyOn(window, "scrollTo").mockImplementation(() => {});
  const now = Date.now();
  const readings = Array.from({ length: 12 }, (_, i) => ({
    device: "local",
    source: "Win32",
    generation: 7,
    at_ms: now - i * 2000,
    ttl_ms: 6000,
    cpu_percent: 35,
    total_bytes: 2 ** 30,
    available_bytes: 2 ** 29,
    process_count: 312,
    receive_bps: i === 1 ? null : 1024,
    send_bps: null,
    volume: { total: 2 ** 34, free: 2 ** 33, at_ms: now },
  }));
  mock
    .mockResolvedValueOnce(init)
    .mockResolvedValueOnce([summary])
    .mockResolvedValueOnce([row])
    .mockResolvedValueOnce(7)
    .mockResolvedValueOnce(readings)
    .mockResolvedValue(undefined);
  const view = mount(App, { attachTo: document.body });
  try {
    await flushPromises();
    useInventory().filter = "demo";
    await view.get("[data-monitor]").trigger("click");
    await view.get("[data-services]").setValue(true);
    await view.get("header button").trigger("click");
    await flushPromises();
    await view.get('input[aria-label="筛选服务"]').setValue("搜索");
    await view.get("select[aria-label=监控指标]").setValue("receive");
    await view.get("select[aria-label=采样范围]").setValue("10");
    expect(view.get("figure").findAll("circle")).toHaveLength(9);
    expect(
      view.get("figure svg path:nth-child(2)").attributes("d").match(/M/g),
    ).toHaveLength(2);
    expect(view.text()).toContain("8.0 / 16.0 GiB");
    const jump = view.get("[data-inventory]");
    (jump.element as HTMLButtonElement).focus();
    await jump.trigger("click");
    await flushPromises();
    expect(
      (view.get('input[aria-label="搜索文件"]').element as HTMLInputElement)
        .value,
    ).toBe("demo");
    await view.get("[data-return]").trigger("click");
    await flushPromises();
    expect(document.activeElement).toBe(jump.element);
    expect(
      (view.get('input[aria-label="筛选服务"]').element as HTMLInputElement)
        .value,
    ).toBe("搜索");
    expect(view.findAll("tbody tr")).toHaveLength(10);
    expect((view.get("select").element as HTMLSelectElement).value).toBe(
      "receive",
    );
    expect(
      mock.mock.calls.filter(([cmd]) => cmd === "start_local"),
    ).toHaveLength(1);
    await jump.trigger("click");
    mock.mockRejectedValueOnce(new Error("offline"));
    await view.get("[data-stop-monitor]").trigger("click");
    await flushPromises();
    expect(view.get("aside [role=alert]").text()).toContain("停止未确认");
    expect(view.find("figure").exists()).toBe(false);
    await view.get("[data-stop-monitor]").trigger("click");
    await flushPromises();
    expect(view.find("aside [role=alert]").exists()).toBe(false);
    expect(
      mock.mock.calls.filter(([cmd]) => cmd === "stop_local"),
    ).toHaveLength(2);
    expect(mock).toHaveBeenCalledWith("stop_local", { generation: 7 });
    expect(view.find("figure").exists()).toBe(false);
  } finally {
    view.unmount();
    scroll.mockRestore();
  }
});
beforeEach(() => {
  mock.mockReset();
  setActivePinia(createPinia());
});
it("keeps sidebar navigation flat without the removed tool pages or the last result shortcut", async () => {
  mock.mockResolvedValueOnce(init).mockResolvedValueOnce([]);
  const view = mount(App);
  try {
    await flushPromises();
    const rail = view.get("aside.wu-rail");
    expect(rail.find("[data-editor]").exists()).toBe(false);
    expect(rail.text()).not.toContain("文本编辑");
    expect(rail.get("button[data-report]").text()).toContain("巡检与报告");
    expect(rail.find("details").exists()).toBe(false);
    expect(rail.text()).not.toContain("更多本机工具");
    for (const gone of ["backups", "apps", "environment", "observe"])
      expect(rail.find(`[data-${gone}]`).exists()).toBe(false);
    const labels = Array.from(rail.element.querySelectorAll(":scope > button"))
      .map((button) => button.textContent?.replace(/\s+/g, " ").trim());
    const cleanup = labels.indexOf("清理与恢复");
    expect(labels.slice(cleanup + 1, cleanup + 6)).toEqual([
      "保护清单",
      "扫描历史",
      "本机进程",
      "巡检与报告",
      "工作区总览",
    ]);
    expect(rail.get("button[data-tasks]").text()).toContain("任务中心");
    expect(rail.get("button[data-access]").text()).toBe("设置");
    expect(rail.find("[data-saved]").exists()).toBe(false);
    expect(rail.text()).not.toContain("上次文本结果");
  } finally {
    view.unmount();
  }
});
it("keeps the active sidebar destination and translates the workspace error in place", async () => {
  mock.mockImplementation(async (op) => {
    if (op === "snapshot") return init;
    if (op === "worktree_manager") throw Error("offline");
    return [];
  });
  const view = mount(App);
  try {
    await flushPromises();
    const rail = view.get("aside.wu-rail");
    const active = rail.get('[aria-current="page"]').element;
    await rail.get("[data-workspace]").trigger("click");
    await flushPromises();
    expect(rail.text()).toContain("工作区打开失败");
    setLanguage("en-US");
    await flushPromises();
    expect(rail.get('[aria-current="page"]').element).toBe(active);
    expect(rail.text()).toContain("Failed to open workspace");
    expect(rail.text()).not.toMatch(/\p{Script=Han}/u);
    expect(rail.get('[aria-keyshortcuts="F1"]').attributes("aria-label")).toBe("Shortcuts");
  } finally {
    view.unmount();
    setLanguage("zh-CN");
    localStorage.removeItem("wumode.deck.language");
  }
});
it("lists a cross-drive scan once and clears history origin on rail navigation", async () => {
  mock.mockImplementation(async (op) => {
    if (op === "snapshot") return init;
    if (op === "scans") return [{...summary, ranges:["C盘","D盘"],available:true}];
    return [];
  });
  const view = mount(App);
  try {
    await flushPromises();
    await view.get("[data-history]").trigger("click");
    expect(view.findAll(".history-line")).toHaveLength(1);
    expect(view.get(".history-list").text()).toContain("跨盘扫描 · C、D 盘");
    await view.get("[data-scan-row]").trigger("click");
    expect(view.find("[data-back-history]").exists()).toBe(true);
    await view.get("[data-history]").trigger("click");
    expect(view.find("[data-back-history]").exists()).toBe(false);
    await view.get("[data-files]").trigger("click");
    expect(view.find("[data-back-history]").exists()).toBe(false);
  } finally { view.unmount(); }
});
it("refreshes after a scan and navigates to local history", async () => {
  mock
    .mockResolvedValueOnce(init)
    .mockResolvedValueOnce([summary])
    .mockResolvedValueOnce([row]);
  const view = mount(App);
  await flushPromises();
  expect(view.text()).toContain("demo.txt");
  expect(view.text()).toContain("未知");
  await view.get("[data-history]").trigger("click");
  expect(view.text()).toContain("已完成");
  view.unmount();
});
it("opens only the indexed history row, preserves search and restores focus after replacement", async () => {
  const scroll = vi.spyOn(window, "scrollTo").mockImplementation(() => {});
  mock
    .mockResolvedValueOnce(init)
    .mockResolvedValueOnce([
      { ...summary, id: 3, status: "cancelled" },
      { ...summary, id: 2 },
      summary,
    ])
    .mockResolvedValueOnce([row]);
  const view = mount(App, { attachTo: document.body });
  try {
    await flushPromises();
    useInventory().filter = "demo";
    await view.get("[data-history]").trigger("click");
    expect(view.findAll("button[data-scan-row]")).toHaveLength(1);
    await view.get('button[data-scan-row="2"]').trigger("click");
    await flushPromises();
    expect(view.text()).toContain("盘点开始于");
    expect(document.activeElement).toBe(
      view.get("[data-back-history]").element,
    );
    expect(
      (view.get('input[aria-label="搜索文件"]').element as HTMLInputElement)
        .value,
    ).toBe("demo");
    mock
      .mockResolvedValueOnce({ ...init, sequence: 2 })
      .mockResolvedValueOnce([
        { ...summary, id: 4 },
        { ...summary, id: 2 },
        summary,
      ])
      .mockResolvedValueOnce([{ ...row, path: "demo-new.txt" }]);
    await useInventory().refresh();
    expect(view.text()).toContain("所选记录的明细已被更新");
    expect(view.text()).toContain("demo-new.txt");
    await view.get("[data-back-history]").trigger("click");
    await flushPromises();
    expect(document.activeElement).toBe(
      view.get('span[data-scan-row="2"]').element,
    );
    expect(view.get("button[data-scan-row]").attributes("data-scan-row")).toBe(
      "4",
    );
  } finally {
    view.unmount();
    scroll.mockRestore();
  }
});
it.each(["review", "proposed"])(
  "requires a fresh visible snapshot for private %s text",
  async (phase) => {
    vi.useFakeTimers();
    const hidden = vi.spyOn(document, "hidden", "get").mockReturnValue(false);
    const snapshot = {
      ...init,
      proposal: {
        phase,
        project: "p",
        ticket: "test",
        revision: 1,
        request: "r",
        native: true,
        text_task: true,
        execution: "run",
        prompt: "private prompt",
        preview: {
          device: "local",
          version: "test",
          epoch: "1",
          proof: "test-only",
          expires: Math.floor(Date.now() / 1000) + 60,
        },
        answer: "private answer",
      },
    };
    let late!: (s: unknown) => void, fresh!: (s: unknown) => void;
    mock
      .mockResolvedValueOnce(snapshot)
      .mockResolvedValueOnce([])
      .mockImplementationOnce(() => new Promise((resolve) => (late = resolve)))
      .mockImplementationOnce(
        () => new Promise((resolve) => (fresh = resolve)),
      );
    const view = mount(App);
    try {
      await vi.advanceTimersByTimeAsync(1);
      expect(view.text()).toContain("private");
      const pending = useInventory().refresh();
      hidden.mockReturnValue(true);
      document.dispatchEvent(new Event("visibilitychange"));
      await vi.advanceTimersByTimeAsync(4100);
      expect(view.text()).not.toContain("private");
      expect(useInventory().state.proposal?.answer).toBeNull();
      expect(useInventory().state.proposal?.preview).toBeUndefined();
      if (phase === "review") {
        expect(view.text()).not.toContain("算术题");
        expect(view.get("[data-approve]").attributes("disabled")).toBeDefined();
        expect(view.get("[data-stop]").attributes("disabled")).toBeUndefined();
      }
      hidden.mockReturnValue(false);
      document.dispatchEvent(new Event("visibilitychange"));
      late({ ...snapshot, sequence: 2 });
      await pending;
      expect(view.text()).not.toContain("private");
      fresh(snapshot);
      await vi.advanceTimersByTimeAsync(1);
      expect(view.text()).toContain("private");
    } finally {
      view.unmount();
      hidden.mockRestore();
      vi.useRealTimers();
    }
  },
);
it("expires a stalled task snapshot, retains local stop and accepts a fresh same-sequence reply", async () => {
  vi.useFakeTimers();
  const snapshot = {
    ...init,
    proposal: {
      phase: "running",
      project: "p",
      ticket: "test",
      revision: 1,
      request: "r",
    },
  };
  mock
    .mockResolvedValueOnce(snapshot)
    .mockResolvedValueOnce([])
    .mockImplementationOnce(() => new Promise(() => {}))
    .mockResolvedValueOnce(snapshot);
  const view = mount(App);
  try {
    await vi.advanceTimersByTimeAsync(1);
    expect(view.text()).toContain("DSH 正在运行");
    // The last good reading expires at 6s. The next poll starts at 250ms
    // and times out at 6250ms, before the successful retry at 6500ms.
    await vi.advanceTimersByTimeAsync(6100);
    expect(view.text()).not.toContain("DSH 正在运行");
    expect(view.text()).toContain("任务状态未知");
    expect(view.get("[data-stop]").attributes("disabled")).toBeUndefined();
    await vi.advanceTimersByTimeAsync(420);
    expect(view.text()).toContain("DSH 正在运行");
  } finally {
    view.unmount();
    vi.useRealTimers();
  }
});
it.each(["scans", "results"])(
  "keeps polling during a stalled %s read and ignores late rows",
  async (stalled) => {
    vi.useFakeTimers();
    let finish!: (rows: unknown[]) => void;
    let attempts = 0;
    let snapshots = 0;
    mock.mockImplementation(async (name) => {
      if (name === "snapshot") {
        snapshots++;
        return init;
      }
      if (name === stalled && ++attempts === 1)
        return new Promise((resolve) => (finish = resolve));
      return name === "scans" ? [summary] : [row];
    });
    const view = mount(App);
    const store = useInventory();
    try {
      await vi.advanceTimersByTimeAsync(5300);
      expect(snapshots).toBeGreaterThan(2);
      expect(attempts).toBe(1);
      await vi.advanceTimersByTimeAsync(3000);
      expect(attempts).toBe(2);
      finish([]);
      await vi.advanceTimersByTimeAsync(1);
      expect(store.stale).toBe(false);
      expect(store.files).toEqual([row]);
      expect(store.error).toBe("");
    } finally {
      view.unmount();
      vi.useRealTimers();
    }
  },
);
it("keeps same-size changes separate from unknown content", async () => {
  const change = {
    added: 0,
    removed: 0,
    resized: 0,
    delta: 0,
    same_size: { changed: 1, unverified: 3 },
  };
  mock
    .mockResolvedValueOnce(init)
    .mockResolvedValueOnce([{ ...summary, change }])
    .mockResolvedValueOnce([row]);
  const view = mount(App);
  await flushPromises();
  mock.mockResolvedValueOnce([]);
  await view.get(".scan-change button").trigger("click");
  expect(view.text()).toContain("1 项内容变化");
  expect(view.text()).toContain("3 项未核对内容");
  view.unmount();
});
it("keeps stale pages out when a filter changes", async () => {
  const store = useInventory();
  store.history = [summary];
  const rows = Array.from({ length: 2001 }, (_, entry) => ({
    ...row,
    entry,
    path: entry === 2000 ? "new.txt" : `old-${entry}.txt`,
  }));
  mock.mockResolvedValueOnce(rows.slice(0, 51));
  await store.load();
  expect(store.more).toBe(true);
  let resolve: (rows: unknown[]) => void;
  mock.mockImplementationOnce(() => new Promise((r) => (resolve = r)));
  const earlier = store.load(50);
  store.filter = "new";
  mock.mockResolvedValueOnce([rows[2000]]);
  await store.load();
  resolve!(rows.slice(50, 101));
  await earlier;
  expect(store.files).toEqual([rows[2000]]);
  expect(store.offset).toBe(0);
  expect(store.more).toBe(false);
  expect(store.files[0].path).toBe("new.txt");
});
it("queries model files without implying residency and rejects late unfiltered results", async () => {
  const store = useInventory();
  store.history = [summary];
  store.filter = "demo";
  let done!: (rows: unknown[]) => void;
  mock.mockImplementationOnce(() => new Promise((r) => (done = r)));
  const earlier = store.load();
  mock.mockResolvedValueOnce([
    { ...row, path: "demo.gguf", category: "model" },
  ]);
  await store.showModels(true);
  done([row]);
  await earlier;
  expect(mock).toHaveBeenLastCalledWith("results", {
    id: 1,
    filter: "demo",
    offset: 0,
    models: true,
  });
  expect(store.files.map((f) => f.path)).toEqual(["demo.gguf"]);
  expect(store.filter).toBe("demo");
});
it("uses a sentinel row and never requests an empty next page", async () => {
  const store = useInventory();
  store.history = [summary];
  mock.mockResolvedValueOnce(Array(51).fill(row));
  await store.load();
  expect(store.files.length).toBe(50);
  expect(store.more).toBe(true);
  mock.mockResolvedValueOnce(Array(50).fill(row));
  await store.load(50);
  expect(store.more).toBe(false);
});
it("passes no path or command from the webview and refuses paused starts", async () => {
  const store = useInventory();
  store.state = { ...init, paused: true };
  await store.start(false);
  expect(mock).not.toHaveBeenCalled();
  store.state = init;
  mock.mockResolvedValueOnce(false);
  await store.start(false);
  expect(mock).toHaveBeenCalledWith("pick_scan", {
    hash: false,
    reconcile: false,
    excludePrivate: false,
  });
  mock.mockResolvedValueOnce(false);
  await store.start(true, true, true);
  expect(mock).toHaveBeenLastCalledWith("pick_scan", {
    hash: false,
    reconcile: false,
    excludePrivate: true,
  });
  expect(mock).toHaveBeenCalledTimes(2);
});
it("keeps the active partial index separate from the complete baseline and gates reconciliation", async () => {
  const store = useInventory();
  mock
    .mockResolvedValueOnce(init)
    .mockResolvedValueOnce([
      { ...summary, id: 2, status: "partial", offline: 1 },
      summary,
    ])
    .mockResolvedValueOnce([row]);
  const view = mount(App);
  await flushPromises();
  expect(view.text()).toContain("已保留上次完整基线");
  expect(mock).toHaveBeenLastCalledWith(
    "results",
    expect.objectContaining({ id: 2 }),
  );
  store.stale = true;
  await store.start(true, true);
  expect(mock).not.toHaveBeenCalledWith("pick_scan", expect.anything());
  store.stale = false;
  mock.mockResolvedValueOnce(false);
  await store.start(true, true);
  expect(mock).toHaveBeenLastCalledWith("pick_scan", {
    hash: false,
    reconcile: false,
    excludePrivate: false,
  });
  view.unmount();
});
it("can cancel while a scan is already running", async () => {
  mock
    .mockResolvedValueOnce({ ...init, busy: true, scan_generation: 1 })
    .mockResolvedValueOnce([]);
  const view = mount(App);
  await flushPromises();
  mock
    .mockResolvedValueOnce(true)
    .mockResolvedValueOnce({ ...init, sequence: 2 })
    .mockResolvedValueOnce([{ ...summary, status: "cancelled" }]);
  await view.get("header button").trigger("click");
  await flushPromises();
  expect(mock).toHaveBeenCalledWith("cancel", { generation: 1 });
  expect(view.text()).toContain("选目录并扫描一次");
  view.unmount();
});

it("never retries a late cancellation against a replacement scan", async () => {
  const store = useInventory();
  store.state = { ...init, busy: true };
  await store.cancel();
  expect(mock).not.toHaveBeenCalled();
  store.state.scan_generation = 1;
  mock.mockResolvedValueOnce(false).mockResolvedValueOnce({
    ...init,
    busy: true,
    scan_generation: 3,
    sequence: 3,
  });
  await store.cancel();
  expect(mock.mock.calls.map(([name]) => name)).toEqual(["cancel", "snapshot"]);
  expect(store.state.scan_generation).toBe(3);
  expect(store.error).toContain("未停止其他扫描");
});

it.each([
  ["matched", "仅供查看"],
  ["mismatch", "未接管任务"],
  ["unavailable", "本机盘点仍可使用"],
  ["checking", "正在通过 Client"],
])("shows a passive %s check with no remote command", async (status, text) => {
  mock
    .mockResolvedValueOnce({ ...init, startup_check: status })
    .mockResolvedValueOnce([]);
  const view = mount(App);
  await flushPromises();
  expect(view.get('[role="status"]').text()).toContain(text);
  expect(mock.mock.calls.map(([name]) => name)).toEqual(["snapshot", "scans"]);
  expect(view.get("header button").attributes("disabled")).toBeUndefined();
  view.unmount();
});
it("keeps local stop available but waits for a new task proof after reconnect without a startup binding", async () => {
  let release!: (floor: number) => void;
  const barrier = new Promise<number>((resolve) => (release = resolve));
  let invalidations = 0;
  let sequence = 1;
  const actions: string[] = [];
  mock.mockImplementation(async (cmd, args) => {
    if (cmd === "snapshot")
      return {
        ...init,
        sequence,
        proposal: {
          phase: "review",
          native: true,
          request: "r",
          execution: "e",
          ticket: "test",
          project: "p",
          revision: 1,
          prompt: "private prompt",
          text_task: true,
          preview: {
            device: "dev",
            epoch: "2",
            version: "test",
            proof: "proof-" + sequence,
            expires: Math.floor(Date.now() / 1000) + 60,
          },
        },
      };
    if (cmd === "invalidate_binding")
      return ++invalidations === 1 ? 2 : barrier;
    if (cmd === "approve_proposal") {
      actions.push((args as { proof: string }).proof);
      return true;
    }
    return [];
  });
  const v = mount(App);
  try {
    await flushPromises();
    expect(v.text()).toContain("private prompt");
    sequence = 2;
    window.dispatchEvent(new Event("offline"));
    await flushPromises();
    window.dispatchEvent(new Event("online"));
    await flushPromises();
    expect(v.text()).not.toContain("private prompt");
    expect(v.get("[data-stop]").attributes("disabled")).toBeUndefined();
    expect(v.get("[data-approve]").attributes("disabled")).toBeDefined();
    release(3);
    await flushPromises();
    expect(v.get("[data-approve]").attributes("disabled")).toBeDefined();
    sequence = 3;
    await useInventory().refresh();
    await flushPromises();
    await v.get("[data-approve]").trigger("click");
    expect(actions).toEqual(["proof-3"]);
  } finally {
    v.unmount();
  }
});
it("rechecks only the original binding after reconnect and ignores delayed disconnect replies", async () => {
  let release!: (n: number) => void;
  const delayed = new Promise<number>((resolve) => {
    release = resolve;
  });
  let invalidations = 0;
  mock.mockImplementation(async (cmd) => {
    if (cmd === "snapshot")
      return {
        ...init,
        sequence: invalidations ? 4 : 1,
        startup_check: invalidations ? "mismatch" : "matched",
      };
    if (cmd === "invalidate_binding")
      return ++invalidations === 1 ? delayed : 3;
    if (cmd === "recheck_binding") return true;
    return [];
  });
  const v = mount(App);
  await flushPromises();
  expect(v.text()).toContain("仅供查看");
  window.dispatchEvent(new Event("offline"));
  await flushPromises();
  expect(v.text()).not.toContain("仅供查看");
  expect(mock.mock.calls.some(([cmd]) => cmd === "recheck_binding")).toBe(
    false,
  );
  window.dispatchEvent(new Event("online"));
  await flushPromises();
  release(2);
  await flushPromises();
  expect(v.text()).toContain("未接管任务");
  expect(mock.mock.calls.filter(([cmd]) => cmd === "recheck_binding")).toEqual([
    ["recheck_binding"],
  ]);
  v.unmount();
  window.dispatchEvent(new Event("online"));
  expect(invalidations).toBe(2);
});
it("filters model candidates before pagination and labels filename precision", async () => {
  const store = useInventory();
  store.modelsOnly = true;
  mock
    .mockResolvedValueOnce(init)
    .mockResolvedValueOnce([summary])
    .mockResolvedValueOnce([
      { ...row, category: "model", precision: "q4_k_m" },
    ]);
  const view = mount(App);
  await flushPromises();
  expect(mock).toHaveBeenCalledWith("results", {
    id: 1,
    models: true,
    offset: 0,
    filter: "",
  });
  expect(view.text()).toContain("精度来自文件名");
  expect(view.text()).toContain("q4_k_m");
  view.unmount();
});

it.each([{quick:true,content_check:true},{quick:false,content_check:false},{}])("hides unavailable duplicate filters %o",async flags=>{
  mock.mockResolvedValueOnce(init).mockResolvedValueOnce([{...summary,...flags}]).mockResolvedValueOnce([row]);
  const view=mount(App);await flushPromises();
  expect(view.find("[data-duplicates]").exists()).toBe(false);view.unmount();
});
it("uses one map and combines file filters", async () => {
  mock
    .mockResolvedValueOnce(init)
    .mockResolvedValueOnce([{...summary,content_check:true}])
    .mockResolvedValueOnce([row]);
  const view = mount(App);
  await flushPromises();
  expect(view.find('[data-space]').exists()).toBe(false)
  expect(view.get('[data-folders]').text()).toBe('本层排名')
  await view.get('nav[aria-label="盘点视图"] button').trigger("click");
  mock.mockResolvedValue([]);
  expect(view.find("[data-duplicates]").exists()).toBe(false);
  expect(view.text()).not.toContain("至少 16 MiB");
  await flushPromises();
  await view.get("[data-model-filter]").trigger("click");
  await flushPromises();
  expect(mock).toHaveBeenLastCalledWith("results", {
    id: 1,
    models: true,
    offset: 0,
    filter: "",
  });
  view.unmount();
});

it("shows Hub development in progress, pending delivery and searchable closed history", async () => {
  const run = { key: "WI-101", title: "测试派发", request:"req", ticket:"abc", turn:2, phase:"running" };
  mock.mockResolvedValueOnce(init).mockResolvedValueOnce([]).mockResolvedValueOnce([]).mockResolvedValueOnce([run]);
  const view=mount(App);
  await flushPromises();
  await view.get("[data-tasks]").trigger("click");
  await flushPromises();
  const tabs=view.findAll(".wu-tabs button");
  await tabs[1].trigger("click");
  expect(view.text()).toContain("第 2 轮");
  const dev=useDevelopment();
  dev.rows=[{...run,phase:"review",summary:"已修改两个文件"}];
  await flushPromises();
  expect(view.text()).toContain("待核对交付");
  expect(view.text()).toContain("已修改两个文件");
  dev.rows=[{...run,phase:"done"}];
  await tabs[2].trigger("click");
  await view.get("[data-filter]").setValue("wi-101");
  expect(view.text()).toContain("已关票");
  dev.rows=[{...run,phase:"done",dispatchPhase:"failed",summary:"原派发失败"}];
  await flushPromises();
  expect(view.text()).toContain("已关票 · 原派发失败，后续已收尾");
  await view.get("[data-filter]").setValue("wi-999");
  expect(view.text()).not.toContain("测试派发");
  view.unmount();
});

it("filters receipts locally and decrypts only an explicitly opened result", async () => {
  const task = {
    tool: "dsh",
    ticket: "abc",
    project: "xyz",
    request: "123",
    cursor: Array(16).fill(7),
    started: 1,
    events: [["exit_ok", 1, true]],
    phase: "proposed",
    pending: 0,
    text: true,
  };
  mock
    .mockResolvedValueOnce(init)
    .mockResolvedValueOnce([])
    .mockResolvedValueOnce([
      task,
      {
        ...task,
        tool: "agy",
        cursor: [2],
        pending: 2,
        phase: "unknown",
        text: false,
      },
    ]);
  const view = mount(App);
  await flushPromises();
  view.get('dialog[aria-labelledby="saved-title"]').element.showModal = vi.fn();
  await view.get("[data-tasks]").trigger("click");
  await flushPromises();
  expect(mock.mock.calls.map(([n]) => n)).toEqual([
    "snapshot",
    "scans",
    "recent_tasks",
    "development_history",
  ]);
  await view.get('[aria-label="记录筛选"]').setValue("pending");
  expect(view.text()).toContain("2 条回执待同步");
  expect(view.text()).toContain("状态待核实");
  expect(view.find("[data-open-answer]").exists()).toBe(false);
  await view.get('[aria-label="记录筛选"]').setValue("");
  await view.get('[aria-label="工具"]').setValue("dsh");
  await view.get('[aria-label="搜索受托任务"]').setValue("ABC");
  expect(view.findAll("article")).toHaveLength(1);
  expect(view.get("ol").text()).toContain("正常退出 · 已送达");
  mock.mockResolvedValueOnce({ ...task, answer: "<img>\nlocal" });
  const openAnswer = view.get("[data-open-answer]");
  expect(openAnswer.text()).toBe("查看结果");
  await openAnswer.trigger("click");
  await flushPromises();
  expect(mock).toHaveBeenLastCalledWith("selected_answer", {
    cursor: task.cursor,
  });
  expect(view.get("pre").text()).toBe("<img>\nlocal");
  expect(view.find("img").exists()).toBe(false);
  mock.mockRejectedValueOnce(new Error("private"));
  await view.get("[data-open-answer]").trigger("click");
  await flushPromises();
  expect(view.find("pre").exists()).toBe(false);
  expect(view.text()).not.toContain("private");
  view.unmount();
});
it("opens the indexed parent directory directly and handles a missing drive", async () => {
  mock
    .mockResolvedValueOnce(init)
    .mockResolvedValueOnce([summary])
    .mockResolvedValueOnce([{ ...row, entry: 42 }])
    .mockRejectedValueOnce(new Error("internal"));
  const v = mount(App);
  await flushPromises();
  expect(v.text()).toContain("打开文件夹");
  mock.mockRejectedValueOnce(new Error("internal"));
  await v.get("td [data-locate]").trigger("click");
  await flushPromises();
  expect(mock).toHaveBeenLastCalledWith("open_index_folder", {id:1,path:row.path,folder:false});
  expect(v.text()).toContain("无法打开文件夹");
  expect(v.text()).not.toContain("internal");
  v.unmount();
});
it("requires local setup before asking for dispatch, without sending the plan", async () => {
  const schedule = {
    tool: "Codex",
    origin: "https://example.invalid",
    ticket: "test",
    request: "bound",
    execution: "exec",
    project: "proj",
    paired_locally: false,
  };
  mock
    .mockResolvedValueOnce({ ...init, schedule })
    .mockResolvedValueOnce([])
    .mockResolvedValueOnce([]);
  const v = mount(App);
  await flushPromises();
  await v.get("[data-tasks]").trigger("click");
  await flushPromises();
  expect(v.find("[data-dispatch]").exists()).toBe(false);
  mock
    .mockResolvedValueOnce(true)
    .mockResolvedValueOnce({
      ...init,
      sequence: 2,
      schedule: { ...schedule, paired_locally: true },
    })
    .mockResolvedValueOnce([]);
  await v.get("main section button").trigger("click");
  await flushPromises();
  expect(mock).toHaveBeenCalledWith("pair_local", { request: "bound" });
  mock
    .mockResolvedValueOnce(false)
    .mockResolvedValueOnce({ ...init, sequence: 2 });
  await v.get("[data-dispatch]").trigger("click");
  await flushPromises();
  expect(mock).toHaveBeenCalledWith("dispatch", { request: "bound" });
  expect(v.text()).toContain("操作未开始");
  v.unmount();
});
it("starts cleanup with no selection and submits only the remaining entry", async () => {
  const records = { rules: [], holds: [] };
  const rows = [
    { entry: 1, relative: "one.tmp", kind: "low", idle_seconds: 40*86400, bytes: 12, allocated: 8 },
    { entry: 2, relative: "two.log", kind: "review", idle_seconds: 40*86400, bytes: 5, allocated: 4 },
  ];
  mock.mockImplementation(
    async (name) =>
      ({
        snapshot: init,
        scans: [summary],
        results: [row],
        cleanup_records: records,
        cleanup_pick: { number: 4, rows },
        cleanup_hold: {items:[2],skipped:0,free_delta:null},
      })[name as string],
  );
  const v = mount(App);
  await flushPromises();
  await v.get("[data-cleanup]").trigger("click");
  await flushPromises();
  await v.get("[data-preview]").trigger("click");
  await flushPromises();
  expect(v.text()).toContain("已选 0 项");
  const inputs = v.findAll("[data-cleanup-entry]");
  expect(inputs).toHaveLength(2);
  await inputs[0].setValue(true);
  await inputs[1].setValue(true);
  expect(v.text()).toContain("已选 2 项 · 17 字节");
  expect(v.get("[data-picked]").text()).toContain("磁盘占用 12 字节");
  expect(v.findAll("[data-picked] li")).toHaveLength(2);
  await inputs[0].setValue(false);
  expect(v.get("[data-picked]").text()).toContain("磁盘占用 4 字节");
  expect(v.get("[data-picked]").text()).toContain("隔离立即释放 0 字节");
  expect(v.get("[data-picked]").text()).toContain("two.log");
  expect(v.get("[data-picked]").text()).not.toContain("one.tmp");
  expect(v.text()).toContain("已选 1 项 · 5 字节");
  await v.get("[data-hold]").trigger("click");
  await flushPromises();
  expect(mock).toHaveBeenCalledWith("cleanup_hold", {
    number: 4,
    entries: [2],
  });
  expect(v.text()).toContain("未确认 · two.log");
  expect(v.findAll("[data-cleanup-entry]")).toHaveLength(0);
  v.unmount();
});
it("invalidates the cleanup selection on leaving the view", async () => {
  mock
    .mockResolvedValueOnce(init)
    .mockResolvedValueOnce([summary])
    .mockResolvedValueOnce([row])
    .mockResolvedValueOnce({ rules: [], holds: [] })
    .mockResolvedValueOnce({ number: 7, rows: [] })
    .mockResolvedValueOnce({ rules: [], holds: [] })
    .mockResolvedValue(undefined);
  const v = mount(App);
  await flushPromises();
  await v.get("[data-cleanup]").trigger("click");
  await flushPromises();
  await v.get("[data-preview]").trigger("click");
  await flushPromises();
  await v.get("aside button").trigger("click");
  expect(mock).toHaveBeenCalledWith("cleanup_discard", { number: 7 });
  v.unmount();
});
it("routes concurrent approval and transfer to the selected task only", async () => {
  const task = {
    request: "a",
    ticket: "T1",
    tool: "AGY",
    status: "ready",
    count: 0,
  };
  const stopped = {
    request: "b",
    ticket: "T2",
    tool: "Codex",
    status: "finished",
    recipient: "receiver",
    card: { phase: "stopped", request: "b" },
  };
  const batch = [
    task,
    stopped,
    { ...stopped, request: "c", card: { phase: "unknown", request: "c" } },
    {
      ...task,
      request: "d",
      status: "running",
      card: {
        phase: "review",
        native: true,
        request: "d",
        ticket: "T4",
        preview: {
          device: "local",
          version: "fixture",
          epoch: "2",
          proof: "only-d",
          expires: Math.floor(Date.now() / 1000) + 60,
        },
      },
    },
  ];
  mock.mockImplementation(async (name) =>
    name === "snapshot"
      ? { ...init, batch }
      : name === "batch_action"
        ? true
        : [],
  );
  const v = mount(App);
  await flushPromises();
  await v.get("[data-tasks]").trigger("click");
  await flushPromises();
  expect(v.text()).toContain("已暂停新调度");
  expect(v.findAll("[data-handoff]")).toHaveLength(1);
  await v.get("[data-handoff]").trigger("click");
  await flushPromises();
  expect(mock).toHaveBeenCalledWith("batch_action", {
    action: "handoff",
    request: "b",
  });
  await v.get("[data-approve]").trigger("click");
  await flushPromises();
  expect(mock).toHaveBeenCalledWith("batch_action", {
    action: "approve_proposal",
    request: "d",
    proof: "only-d",
  });
  expect(v.get("[data-batch-start]").attributes("disabled")).toBeDefined();
  v.unmount();
});
it("shows the receiving session check without offering dispatch", async () => {
  mock.mockImplementation(async (name) =>
    name === "snapshot" ? { ...init, handoff_check: "matched" } : [],
  );
  const v = mount(App);
  await flushPromises();
  await v.get("[data-tasks]").trigger("click");
  await flushPromises();
  expect(v.text()).toContain("尚未启动执行");
  expect(v.find("[data-batch-start]").exists()).toBe(false);
  expect(mock.mock.calls.some(([op]) => op === "dispatch")).toBe(false);
  v.unmount();
});
it("keeps interrupted moves visible until an explicit restore", async () => {
  const holds = ["pending", "returning"].map((phase, id) => ({
    phase,
    id: id + 1,
    relative: "sample.tmp",
    bytes: 3,
    at: 1,
  }));
  mock.mockImplementation(async (op) =>
    op === "snapshot"
      ? init
      : op === "cleanup_records"
        ? {
            holds,
            rules: [],
            audit: [
              {
                id: 1,
                object: "10-3",
                action: "hold",
                outcome: "unconfirmed",
                at: 1,
              },
            ],
          }
        : [],
  );
  const v = mount(App);
  await flushPromises();
  await v.get("[data-cleanup]").trigger("click");
  await flushPromises();
  expect(v.text()).toContain("隔离中断");
  expect(v.text()).toContain("恢复中断");
  expect(v.text()).toContain("核对并恢复");
  expect(v.text()).toContain("当时未确认");
  expect(v.text()).toContain("10-3");
  expect(mock.mock.calls.some(([op]) => op === "cleanup_pick")).toBe(false);
  v.unmount();
});
it("updates the 30 day boundary without initiating cleanup", async () => {
  const now = Date.now();
  const at = Math.floor(now / 1000) - 30 * 86400 + 1;
  const holds = [
    { id: 7, relative: "boundary.tmp", bytes: 1, phase: "held", at },
  ];
  mock.mockImplementation(
    async (op) =>
      ({
        snapshot: init,
        scans: [summary],
        results: [row],
        cleanup_records: { holds, rules: [], audit: [] },
      })[op as string],
  );
  vi.useFakeTimers({ toFake: ["setInterval", "clearInterval", "Date"] });
  vi.setSystemTime(now);
  const v = mount(App);
  try {
    await flushPromises();
    await v.get("[data-cleanup]").trigger("click");
    await flushPromises();
    expect((v.get("[data-due]").element as HTMLInputElement).checked).toBe(
      false,
    );
    await v.get("[data-due]").setValue(true);
    expect(v.text()).toContain("暂无到期文件");
    await vi.advanceTimersByTimeAsync(1000);
    expect(v.text()).toContain("boundary.tmp");
    expect(v.findAll("[data-purge]")).toHaveLength(1);
    expect(mock.mock.calls.some(([op]) => op === "cleanup_pick")).toBe(false);
  } finally {
    v.unmount();
    vi.useRealTimers();
  }
});
it("keeps expiry manual and only submits explicitly selected low risk rows", async () => {
  const rows = [
    { entry: 1, kind: "low", idle_seconds: 40*86400, relative: "a.tmp", bytes: 3 },
    { entry: 2, kind: "review", idle_seconds: 40*86400, relative: "b.log", bytes: 4 },
    { entry: 3, kind: "low", idle_seconds: 40*86400, relative: "c.tmp", bytes: 7 },
  ];
  const holds = [
    { id: 7, relative: "old.tmp", bytes: 1, phase: "held", at: 1 },
    {
      id: 8,
      relative: "recent.tmp",
      bytes: 1,
      phase: "held",
      at: Date.now() / 1000,
    },
    { id: 9, relative: "uncertain.tmp", bytes: 1, phase: "purging", at: 1 },
  ];
  mock.mockImplementation(
    async (op) =>
      ({
        snapshot: init,
        scans: [summary],
        results: [row],
        cleanup_records: { rules: [], holds },
        cleanup_pick: { number: 8, rows },
        cleanup_hold: {items:[],skipped:0,free_delta:null},
      })[op as string],
  );
  const v = mount(App);
  await flushPromises();
  await v.get("[data-cleanup]").trigger("click");
  await flushPromises();
  expect(v.findAll("[data-purge]")).toHaveLength(2);
  expect(v.text()).toContain("清除结果待核对");
  await v.get("[data-due]").setValue(true);
  expect(v.findAll("[data-purge]")).toHaveLength(1);
  expect(mock.mock.calls.some(([op]) => op === "cleanup_pick")).toBe(false);
  await v.get("[data-purge]").trigger("click");
  await flushPromises();
  expect(mock).toHaveBeenCalledWith("cleanup_pick", {
    id: 7,
    action: "expire",
  });
  await v.get("[data-preview]").trigger("click");
  await flushPromises();
  expect(v.get("[data-delete-low]").attributes("disabled")).toBeDefined();
  await v.findAll("main section label input")[1].setValue(true);
  expect(v.get("[data-delete-low]").attributes("disabled")).toBeDefined();
  await v.get("[data-all-low]").trigger("click");
  expect(v.text()).toContain("已选 2 项 · 10 字节");
  expect(v.get("[data-picked]").text()).toContain("磁盘占用 未知");
  expect(v.get("[data-picked]").text()).not.toContain("b.log");
  await v.get("[data-preview]").trigger("click");
  await flushPromises();
  expect(v.find("[data-picked]").exists()).toBe(false);
  expect(v.get("[data-delete-low]").attributes("disabled")).toBeDefined();
  await v.get("[data-all-low]").trigger("click");
  await v.findAll("[data-cleanup-entry]")[2].setValue(false);
  expect(v.get("[data-picked]").text()).not.toContain("c.tmp");
  expect(v.text()).toContain("已选 1 项 · 3 字节");
  await v.get("[data-delete-low]").trigger("click");
  await flushPromises();
  expect(mock).toHaveBeenCalledWith("cleanup_hold", {
    number: 8,
    entries: [1],
    permanent: true,
  });
  expect(v.find("[data-delete-low]").exists()).toBe(false);
  expect(v.get(".cleanup-result").text()).toContain("已删除 1 个文件");
  expect(v.get(".cleanup-result").text()).toContain("空间变化未核实");
  v.unmount();
});
it("cancels the requested preflight, queued work or running task without approving another", async () => {
  const batch = ["checking", "queued", "running"].map((phase, i) => ({
    request: "request" + i,
    ticket: "job" + i,
    tool: "Codex",
    status: phase === "queued" ? "queued" : "running",
    card:
      phase === "queued"
        ? null
        : { request: "request" + i, phase, native: true, codex: true },
  }));
  mock.mockImplementation(async (op) =>
    op === "snapshot" ? { ...init, batch } : op === "batch_action" ? true : [],
  );
  const v = mount(App);
  await flushPromises();
  await v.get("[data-tasks]").trigger("click");
  await flushPromises();
  const cards = v.findAll(".queue article");
  expect(cards).toHaveLength(3);
  for (const [i, card] of cards.entries()) {
    await card.get("button").trigger("click");
    await flushPromises();
    expect(mock).toHaveBeenCalledWith("batch_action", {
      action: "stop_proposal",
      request: "request" + i,
    });
  }
  expect(mock.mock.calls.filter(([op]) => op === "batch_action")).toHaveLength(
    3,
  );
  v.unmount();
});
it("only estimates finished work on demand without invoking cleanup", async () => {
  mock.mockImplementation(async (op) =>
    op === "snapshot"
      ? init
      : op === "cleanup_records"
        ? { holds: [], rules: [] }
        : op === "completed_estimate"
          ? {
              kind: "linked",
              total: 22,
              dependencies: 19,
              bytecode: 5,
              candidates: 1,
              samples: [["__pycache__\\app.b.pyc", 5]],
              skipped: 1,
              modules_bytes: 4,
              venv_bytes: 0,
              pnpm_found: false,
              uv_found: true,
              pnpm: true,
              uv: false,
            }
          : [],
  );
  const v = mount(App);
  await flushPromises();
  await v.get("[data-cleanup]").trigger("click");
  await flushPromises();
  expect(mock.mock.calls.some(([op]) => op === "completed_estimate")).toBe(
    false,
  );
  await v.get("[data-tree-estimate]").trigger("click");
  await flushPromises();
  expect(v.text()).toContain("依赖及缓存 19 字节");
  expect(v.text()).toContain("pnpm 齐全");
  expect(v.text()).toContain("node_modules · 4 字节 · pnpm 默认位置未找到");
  expect(v.text()).toContain(".venv · 0 字节 · uv 找到入口");
  expect(v.text()).toContain("app.b.pyc");
  expect(
    mock.mock.calls.some(
      ([op]) => op === "cleanup_hold" || op === "cleanup_pick",
    ),
  ).toBe(false);
  v.unmount();
});
it("requests a separate native dependency preview and handles conflicts", async () => {
  let conflict = false;
  mock.mockImplementation(async (op) => {
    if (op === "snapshot") return init;
    if (op === "cleanup_records") return { holds: [], rules: [] };
    if (op === "completed_dependencies") {
      if (conflict) throw new Error("conflict");
      return 123;
    }
    return [];
  });
  const v = mount(App);
  await flushPromises();
  await v.get("[data-cleanup]").trigger("click");
  await flushPromises();
  await v.get("[data-dep-tool]").setValue("pnpm");
  await v.get("[data-dep-stage]").trigger("click");
  await flushPromises();
  expect(mock).toHaveBeenCalledWith("completed_dependencies", {
    tool: "pnpm",
    restore: false,
  });
  expect(v.text()).toContain("核验 123 字节，释放空间为 0");
  conflict = true;
  await v.get("[data-dep-restore]").trigger("click");
  await flushPromises();
  expect(mock).toHaveBeenCalledWith("completed_dependencies", {
    tool: "pnpm",
    restore: true,
  });
  expect(v.text()).toContain("保留两处内容");
  v.unmount();
});
it("keeps local ancestry distinct from remote delivery and reports measured allocations", async () => {
  mock.mockImplementation(async (op, args) => {
    if (op === "snapshot") return init;
    if (op === "cleanup_records") return { holds: [], rules: [] };
    if (op === "local_delivery")
      return { head: "aa", target: "bb", checked: 3, included: null };
    if (op === "completed_dependencies")
      return (args as { compress: boolean }).compress
        ? { before: 4096, after: 2048 }
        : { before: 2048, after: 4096 };
    return [];
  });
  const v = mount(App);
  await flushPromises();
  await v.get("[data-cleanup]").trigger("click");
  await flushPromises();
  await v.get("[data-tree-delivery]").trigger("click");
  await flushPromises();
  expect(v.text()).toContain("证据不足");
  expect(v.text()).toContain("不能确认远端");
  await v.get("[data-dep-store]").setValue(true);
  await v.get("[data-dep-compress]").trigger("click");
  await flushPromises();
  expect(mock).toHaveBeenCalledWith("completed_dependencies", {
    tool: "uv",
    restore: true,
    shared: true,
    compress: true,
  });
  expect(v.text()).toContain("释放 " + (2048).toLocaleString() + " 字节");
  await v.get("[data-dep-expand]").trigger("click");
  await flushPromises();
  expect(v.text()).toContain("增加 " + (2048).toLocaleString() + " 字节");
  v.unmount();
});
it("only queries an explicit pull and clears evidence on changes", async () => {
  mock.mockImplementation(async (op) => {
    if (op === "snapshot") return init;
    if (op === "cleanup_records") return { holds: [], rules: [] };
    if (op === "remote_delivery")
      return {
        ticket: "fixture",
        hub_ticket: "TEST-1",
        checks: 0,
        state: "merged",
        target: "main",
        head: "abc",
        included: true,
      };
    return [];
  });
  const v = mount(App);
  await flushPromises();
  await v.get("[data-cleanup]").trigger("click");
  await flushPromises();
  const url = "https://github.com/example/sample/pull/2";
  await v.get("[data-pr-link]").setValue(url);
  expect(mock.mock.calls.some(([op]) => op === "remote_delivery")).toBe(false);
  await v.get("[data-remote-delivery]").trigger("click");
  await flushPromises();
  expect(mock).toHaveBeenCalledWith("remote_delivery", { url });
  expect(v.text()).toContain("目标分支已包含合并提交");
  expect(v.text()).toContain("匹配本机交付工单 fixture");
  await v.get("[data-hub-key]").setValue("test-1");
  expect(v.text()).not.toContain("匹配本机交付工单 fixture");
  await v.get("[data-remote-delivery]").trigger("click");
  await flushPromises();
  expect(mock).toHaveBeenCalledWith("remote_delivery", {
    url,
    ticket: "TEST-1",
  });
  expect(v.text()).toContain("Hub 当前交付已匹配 TEST-1");
  expect(v.text()).toContain("无远端检查记录");
  mock.mockResolvedValueOnce({
    state: "merged",
    target: "main",
    head: "abc",
    included: true,
    checks: null,
    hub_ticket: "TEST-1",
  });
  await v.get("[data-remote-delivery]").trigger("click");
  await flushPromises();
  expect(v.text()).toContain("不能确认交付");
  expect(v.text()).not.toContain("Hub 当前交付已匹配");
  mock.mockRejectedValueOnce("unknown");
  await v.get("[data-remote-delivery]").trigger("click");
  await flushPromises();
  expect(v.text()).toContain("远端状态未知");
  expect(v.text()).not.toContain("Hub 当前交付已匹配");
  expect(v.text()).not.toContain("目标分支已包含合并提交");
  mock.mockResolvedValueOnce(null);
  await v.get("[data-remote-delivery]").trigger("click");
  await flushPromises();
  expect(v.get("[data-remote-status]").text()).toBe("已取消查询。");
  await v.get("[data-remote-delivery]").trigger("click");
  await flushPromises();
  expect(v.text()).toContain("目标分支已包含合并提交");
  mock.mockResolvedValueOnce(null);
  await v.get("[data-tree-delivery]").trigger("click");
  await flushPromises();
  expect(v.text()).not.toContain("目标分支已包含合并提交");
  await v.get("[data-remote-delivery]").trigger("click");
  await flushPromises();
  expect(v.text()).toContain("目标分支已包含合并提交");
  await v.get("[data-pr-link]").setValue("");
  expect(v.text()).not.toContain("目标分支已包含合并提交");
  await v.get("[data-remote-delivery]").trigger("click");
  await flushPromises();
  expect(mock).toHaveBeenCalledWith("remote_delivery", {
    url: "",
    ticket: "TEST-1",
  });
  mock.mockRejectedValueOnce("historical_delivery");
  await v.get("[data-remote-delivery]").trigger("click");
  await flushPromises();
  expect(v.get("[data-remote-status]").text()).toContain("只有历史交付");
  expect(v.get("[data-remote-status]").text()).toContain("未查询 GitHub");
  expect(v.text()).not.toContain("Hub 当前交付已匹配");
  v.unmount();
});
it("requires a ticket for checkout parking and recovers offline without sending paths", async () => {
  mock.mockImplementation(async (op, args) => {
    if (op === "snapshot") return init;
    if (op === "cleanup_records") return { holds: [], rules: [] };
    if (op === "completed_tree") {
      if ((args as { restore: boolean }).restore) return [2, 8];
      throw "interrupted";
    }
    return [];
  });
  const v = mount(App);
  await flushPromises();
  await v.get("[data-cleanup]").trigger("click");
  await flushPromises();
  expect(v.get("[data-tree-hold]").attributes("disabled")).toBeDefined();
  await v.get("[data-hub-key]").setValue("test-2");
  await v.get("[data-tree-hold]").trigger("click");
  await flushPromises();
  expect(mock).toHaveBeenCalledWith("completed_tree", {
    restore: false,
    ticket: "TEST-2",
    url: "",
  });
  expect(v.text()).toContain("操作未确认");
  await v.get("[data-tree-return]").trigger("click");
  await flushPromises();
  expect(mock).toHaveBeenCalledWith("completed_tree", {
    restore: true,
    ticket: "",
    url: "",
  });
  expect(v.text()).toContain("已恢复 2 个文件");
  v.unmount();
});
it("ignores the removed staging link and stale copy state", async () => {
  const prior = window.location.hash;
  window.location.hash = "staging";
  mock.mockImplementation(async (op) =>
    op === "snapshot" ? { ...init, copy: { phase: "copying" } } : [],
  );
  const v = mount(App);
  try {
    await flushPromises();
    expect(v.find("[data-staging]").exists()).toBe(false);
    expect(v.find("aside details").exists()).toBe(false);
    for (const gone of ["backups", "apps", "environment", "observe"])
      expect(v.find(`[data-${gone}]`).exists()).toBe(false);
    expect(v.text()).not.toMatch(/跨卷暂存|选择源和目标|迁移或回退缓存/);
    expect(mock.mock.calls.map(([op]) => op)).not.toContain("stage_copy");
  } finally {
    v.unmount();
    window.location.hash = prior;
  }
});
it("retains monitor filters only and requires a fresh opt-in after visiting Vault", async () => {
  let id = 0;
  mock.mockImplementation(async (op) => {
    if (op === "snapshot")
      return {
        ...init,
        batch: [
          {
            request: "a",
            status: "running",
            card: { request: "a", phase: "running" },
          },
        ],
      };
    if (op === "patrol") return { choices: [], plan: { roots: [], alerts: false }, rows: [] };
    if (op === "start_local") return ++id;
    if (op === "read_local")
      return [
        {
          generation: id,
          device: "local",
          source: "Win32",
          at_ms: Date.now(),
          ttl_ms: 6000,
          cpu_percent: 48,
          available_bytes: 1024,
          total_bytes: 2048,
          process_count: 234,
        },
      ];
    return [];
  });
  const v = mount(App);
  await flushPromises();
  const open = async () => {
    await v.get("[data-monitor]").trigger("click");
    await flushPromises();
    expect(v.find("[data-sample-limit]").exists()).toBe(false);
    await v.get("main header button").trigger("click");
    await flushPromises();
  };
  await open();
  await v.get("[data-metric=processes]").trigger("click");
  await v.get("[data-sample-limit]").setValue("10");
  await v.get("[data-active-requests]").setValue(true);
  expect(v.text()).toContain("执行中 1");
  await v.get("[data-monitor-vault]").trigger("click");
  await flushPromises();
  expect(mock).toHaveBeenCalledWith("stop_local", { generation: 1 });
  await open();
  expect(v.get("[data-metric=processes]").attributes("aria-pressed")).toBe(
    "true",
  );
  expect(
    (v.get("[data-sample-limit]").element as HTMLSelectElement).value,
  ).toBe("10");
  expect(v.text()).not.toContain("执行中 1");
  v.unmount();
});
it("keeps keyboard navigation scoped to the current panel and restores focus", async () => {
  mock
    .mockResolvedValueOnce(init)
    .mockResolvedValueOnce([summary])
    .mockResolvedValueOnce([row, { ...row, path: "second.txt", entry: 2 }]);
  const v = mount(App, { attachTo: document.body });
  await flushPromises();
  try {
    const dialog = v.get('dialog[aria-labelledby="desk-title"]')
      .element as HTMLDialogElement;
    dialog.showModal = () => {
      dialog.open = true;
      dialog.querySelector("button")?.focus();
    };
    dialog.close = () => {
      dialog.open = false;
      dialog.dispatchEvent(new Event("close"));
    };
    const send = async (key: string, options: KeyboardEventInit = {}) => {
      window.dispatchEvent(
        new KeyboardEvent("keydown", { key, cancelable: true, ...options }),
      );
      await flushPromises();
    };
    await send("f", { ctrlKey: true });
    const input = v.get("[data-filter]");
    expect(document.activeElement).toBe(input.element);
    await input.setValue("demo");
    for (const [key, mods, title] of [
      ["F1", {}, "键盘快捷键"],
      ["Home", { altKey: true }, "需处理"],
    ] as const) {
      await send(key, mods);
      expect(dialog.open).toBe(true);
      expect(dialog.querySelector("h2")?.textContent).toBe(title);
      await send("Escape");
      expect(useInventory().filter).toBe("demo");
      dialog.close();
      expect(document.activeElement).toBe(input.element);
    }
    Object.assign(HTMLDialogElement.prototype, {
      showModal: vi.fn(),
      close: vi.fn(),
    });
    try {
      await send("E", { ctrlKey: true, shiftKey: true });
      expect(v.get("#access-title").text()).toBe("设置");
      await v.get('[aria-label="关闭设置"]').trigger("click");
    } finally {
      Reflect.deleteProperty(HTMLDialogElement.prototype, "showModal");
      Reflect.deleteProperty(HTMLDialogElement.prototype, "close");
    }
    await send("Escape");
    expect(useInventory().filter).toBe("");
    await v.get('nav[aria-label="盘点视图"] button').trigger("click");
    const rows = v.findAll("td summary");
    (rows[0].element as HTMLElement).focus();
    await send("ArrowDown");
    expect(document.activeElement).toBe(rows[1].element);
    await rows[1].trigger("click");
    await send("Escape");
    expect(rows[1].element.closest("details")?.open).toBe(false);
  } finally {
    v.unmount();
  }
});
it("separates diff-only evidence from build, tests and confirmed delivery", async () => {
  const task = {
    tool: "codex",
    change: true,
    cursor: [3],
    ticket: "t",
    request: "r",
    project: "p",
    started: 1,
    pending: 1,
    phase: "diff",
    events: [["diff", 1, false]],
    checks: {
      diff: "Passed",
      build: "NotRun",
      unit: "NotRun",
      integration: "NotRun",
    },
  };
  mock
    .mockResolvedValueOnce(init)
    .mockResolvedValueOnce([])
    .mockResolvedValueOnce([
      task,
      {
        ...task,
        cursor: [4],
        phase: "complete",
        events: [["hub_confirmed", 2, true]],
        checks: null,
      },
      { ...task, cursor: [5], phase: "proposed", change: false, checks: null },
    ]);
  const v = mount(App);
  await flushPromises();
  await v.get("[data-tasks]").trigger("click");
  await flushPromises();
  await v.get('[aria-label="记录筛选"]').setValue("changes");
  const rows = v.findAll("article");
  expect(rows).toHaveLength(2);
  expect(rows[0].text()).toContain("差异检查 · 通过");
  for (const label of ["编译", "单元测试", "集成测试"])
    expect(rows[0].text()).toContain(label + " · 未运行");
  expect(rows[0].text()).toContain("待同步");
  expect(rows[1].text()).toContain("回执不一致");
  expect(rows[1].text()).not.toContain("Hub 已确认交付");
  expect(rows[1].text()).not.toContain("本机完成");
  await v.get('[aria-label="记录筛选"]').setValue("unknown");
  expect(v.findAll("article")).toHaveLength(1);
  v.unmount();
});
it("distinguishes an unavailable drive from a missing item and clears stale probes", async () => {
  const hold = {
    id: 3,
    relative: "sample.tmp",
    bytes: 5,
    phase: "held",
    at: 100,
  };
  let state = "online";
  mock.mockImplementation(async (op) => {
    if (op === "cleanup_probe") {
      if (state === "offline") throw Error("unavailable");
      return state === "online";
    }
    return {
      snapshot: init,
      scans: [summary],
      results: [row],
      cleanup_records: { holds: [hold], rules: [], audit: [] },
    }[op as string];
  });
  const v = mount(App);
  await flushPromises();
  await v.get("[data-cleanup]").trigger("click");
  await flushPromises();
  vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
  try {
    for (const [next, message] of [
      ["online", "检查时隔离文件在位"],
      ["offline", "无法确认位置"],
      ["absent", "未找到隔离文件"],
      ["online", "检查时隔离文件在位"],
    ]) {
      state = next;
      await v.get("[data-probe]").trigger("click");
      await flushPromises();
      expect(v.text()).toContain(message);
      expect(v.text().includes("检查时隔离文件在位")).toBe(next === "online");
      expect(v.text()).toContain("sample.tmp");
    }
    await vi.advanceTimersByTimeAsync(15000);
    expect(v.text()).not.toContain("检查时隔离文件在位");
    expect(v.text()).toContain("sample.tmp");
  } finally {
    v.unmount();
    vi.useRealTimers();
  }
});
it("looks up an operation without triggering another move", async () => {
  const audit = {
    id: 81,
    object: "3-2",
    action: "hold",
    outcome: "verified",
    at: 100,
  };
  mock.mockImplementation(
    async (op) =>
      ({
        snapshot: init,
        scans: [summary],
        results: [row],
        cleanup_records: { holds: [], rules: [], audit: [audit] },
        cleanup_operation: { audit, hold: 3, phase: "restored" },
      })[op as string],
  );
  const v = mount(App);
  await flushPromises();
  await v.get("[data-cleanup]").trigger("click");
  await flushPromises();
  await v.get("[data-operation]").trigger("click");
  await flushPromises();
  expect(v.get("[data-operation-result]").text()).toContain("隔离 #3 · 已恢复");
  expect(mock).toHaveBeenCalledWith("cleanup_operation", { id: 81 });
  expect(
    mock.mock.calls.some(
      (c) => c[0] === "cleanup_hold" || c[0] === "cleanup_pick",
    ),
  ).toBe(false);
  v.unmount();
});
it.each(["cancel", "confirmed", "unknown"])(
  "disconnects only a confirmed execution (%s)",
  async (mode) => {
    const schedule = {
      tool: "Codex",
      origin: "https://example.invalid",
      ticket: "test",
      request: "bound",
      execution: "exec",
      device: "expected",
      project: "proj",
      paired_locally: true,
    };
    mock
      .mockResolvedValueOnce({ ...init, schedule })
      .mockResolvedValueOnce([])
      .mockResolvedValueOnce([]);
    const v = mount(App);
    await flushPromises();
    await v.get("[data-tasks]").trigger("click");
    await flushPromises();
    if (mode === "unknown") mock.mockRejectedValueOnce("lost");
    else mock.mockResolvedValueOnce(mode === "confirmed");
    mock
      .mockResolvedValueOnce({
        ...init,
        sequence: 2,
        schedule:
          mode === "confirmed"
            ? null
            : { ...schedule, paired_locally: mode === "cancel" },
      })
      .mockResolvedValueOnce([]);
    await v.get("[data-disconnect]").trigger("click");
    await flushPromises();
    expect(mock).toHaveBeenCalledWith("disconnect_local", { request: "bound" });
    expect(v.text()).toContain(
      mode === "confirmed"
        ? "Hub 已撤销"
        : mode === "cancel"
          ? "未执行断开"
          : "未确认断开",
    );
    expect(v.find("[data-dispatch]").exists()).toBe(mode === "cancel");
    expect(v.find("[data-restore-binding]").exists()).toBe(mode === "unknown");
    v.unmount();
  },
);
it("restores only the current native pairing and never dispatches on failure", async () => {
  const schedule = {
    tool: "Codex",
    origin: "https://example.invalid",
    ticket: "test",
    request: "bound",
    execution: "exec",
    device: "expected",
    project: "proj",
    paired_locally: false,
  };
  mock
    .mockResolvedValueOnce({ ...init, schedule })
    .mockResolvedValueOnce([])
    .mockResolvedValueOnce([]);
  const v = mount(App);
  await flushPromises();
  await v.get("[data-tasks]").trigger("click");
  await flushPromises();
  mock.mockRejectedValueOnce("重新认证");
  await v.get("[data-restore-binding]").trigger("click");
  await flushPromises();
  expect(mock).toHaveBeenCalledWith("pair_local", {
    request: "bound",
    restore: true,
  });
  expect(v.text()).toContain("重新认证");
  expect(v.find("[data-dispatch]").exists()).toBe(false);
  v.unmount();
});
it("tray scan requests fresh metadata-only consent once and never reuses a saved grant", async () => {
  mock.mockResolvedValueOnce(init).mockResolvedValueOnce([]);
  const app = mount(App);
  await flushPromises();
  mock.mockClear();
  mock.mockResolvedValueOnce(false);
  const fire = () => window.dispatchEvent(new Event("wumode-tray-scan"));
  fire();
  fire();
  await flushPromises();
  expect(mock.mock.calls).toEqual([
    ["pick_scan", { hash: false, reconcile: false, excludePrivate: false }],
  ]);
  app.unmount();
  fire();
  await flushPromises();
  expect(mock).toHaveBeenCalledTimes(1);
});
it("explains checkout protection without invoking any action", async () => {
  const states = [
    "main",
    "locked",
    "dirty",
    "open",
    "extra",
    "detached",
    "clean",
  ];
  mock.mockImplementation(async (op) => {
    if (op === "snapshot") return init;
    if (op === "cleanup_records") return { holds: [], rules: [] };
    if (op === "checkout_status") return states.shift();
    return [];
  });
  const v = mount(App);
  await flushPromises();
  await v.get("[data-cleanup]").trigger("click");
  await flushPromises();
  for (const reason of [
    "这是主仓库",
    "已被 Git 锁定",
    "未提交修改",
    "文件正在使用",
    "未跟踪",
    "游离 HEAD",
    "文件内容一致",
  ]) {
    await v.get("[data-checkout-status]").trigger("click");
    await flushPromises();
    expect(v.text()).toContain(reason);
  }
  expect(
    mock.mock.calls.filter(
      ([op]) => op === "completed_tree" || op === "remote_delivery",
    ),
  ).toHaveLength(0);
  v.unmount();
});
it("refreshes the inbox between groups without duplicate requests or stale quota", async () => {
  let seq = 0;
  const runs = [
    ["review", "change_review", "running"],
    ["review", "stopping"],
    ["applying", "starting", "reconciling"],
  ];
  const free = [40, 30, null];
  mock.mockImplementation(async (op) => {
    if (op === "snapshot") {
      const cards = runs[seq].map((phase, i) => ({
        card: { request: String(i + 1), phase },
      }));
      return { ...init, sequence: seq + 1, batch: [...cards, cards[0]] };
    }
    if (op === "patrol") return { rows: [], choices: [], plan: { alerts: false, roots: [] } };
    if (op === "selected_capacity") {
      const n = free[seq];
      if (n === null) throw new Error("offline");
      return [
        { drive: "C", total: String(100 * 2 ** 30), free: String(n * 2 ** 30) },
      ];
    }
    return [];
  });
  const v = mount(App, { attachTo: document.body });
  await flushPromises();
  try {
    const dialog = v.get('dialog[aria-labelledby="desk-title"]')
      .element as HTMLDialogElement;
    dialog.showModal = () => {
      dialog.open = true;
    };
    dialog.close = () => {
      dialog.open = false;
      dialog.dispatchEvent(new Event("close"));
    };
    for (seq = 0; seq < 3; seq++) {
      await v.get("[data-history]").trigger("click");
      await useInventory().refresh();
      await v.findAll("aside button")[0].trigger("click");
      await v
        .findAll("aside button")
        .find((b) => b.text().includes("需处理"))!
        .trigger("click");
      await flushPromises();
      const panel = v.get('dialog[aria-labelledby="desk-title"]');
      expect(panel.text()).toContain("需确认 " + (2 - seq));
      expect(panel.text()).toContain("运行中 " + Number(seq === 0));
      if (seq === 1) expect(panel.text()).toContain("停止中 1");
      if (seq === 2)
        for (const label of ["启动中 1", "写入中 1", "等待或核对中 1"])
          expect(panel.text()).toContain(label);
      expect(panel.find("progress").exists()).toBe(false);
      expect(panel.text()).not.toContain("核对磁盘容量");
      dialog.close();
      await v.get("[data-report]").trigger("click");
      await flushPromises();
      const report = v.get("main");
      await report
        .findAll("button")
        .find((b) => b.text().includes("核对磁盘容量"))!
        .trigger("click");
      await flushPromises();
      if (seq === 2) {
        expect(report.text()).toContain("容量不可用");
        expect(report.find("progress").exists()).toBe(false);
      } else expect(report.text()).toContain(free[seq] + ".00 GiB");
      await flushPromises();
    }
  } finally {
    v.unmount();
  }
});
it("keeps the dependency plan read-only and separates unknown from included", async () => {
  let included: boolean | null = null;
  mock.mockImplementation(async (op, args) => {
    if (op === "snapshot") return init;
    if (op === "cleanup_records") return { holds: [], rules: [] };
    if (op === "completed_dependencies") {
      expect(args).toEqual({ tool: "uv", restore: false, preview: true });
      return { included, files: 1, bytes: 8, shared: 0 };
    }
    return [];
  });
  const v = mount(App);
  await flushPromises();
  await v.get("[data-cleanup]").trigger("click");
  await flushPromises();
  for (const [value, text] of [
    [null, "本地提交关系未知"],
    [false, "尚未包含工作树提交"],
    [true, "已包含工作树提交"],
  ] as const) {
    included = value;
    await v.get("[data-dep-preview]").trigger("click");
    await flushPromises();
    expect(v.text()).toContain(text);
    expect(v.text()).toContain("本次未移动文件");
  }
  expect(
    mock.mock.calls.filter(([op]) => op === "completed_dependencies"),
  ).toHaveLength(3);
  await v.get("[data-dep-tool]").setValue("pnpm");
  expect(v.text()).not.toContain("本次未移动文件");
  v.unmount();
});

it("reopens a historical range read-only and returns to current files", async () => {
  mock
    .mockResolvedValueOnce(init)
    .mockResolvedValueOnce([
      { ...summary, id: 2, available: true },
      { ...summary, ranges: ["C盘", "D盘"], available: true },
    ])
    .mockResolvedValueOnce([row]);
  const view = mount(App);
  await flushPromises();
  await view.get("[data-history]").trigger("click");
  expect(view.text()).toContain("C盘、D盘");
  mock.mockResolvedValueOnce([{ ...row, path: "previous.txt" }]);
  await view
    .findAll("button")
    .filter((b) => b.text() === "查看明细")[1]
    .trigger("click");
  await flushPromises();
  expect(view.text()).toContain("previous.txt");
  expect(view.text()).toContain("历史快照");
  mock.mockResolvedValueOnce([row]);
  await view
    .findAll("button")
    .find((b) => b.text() === "返回最新结果")!
    .trigger("click");
  await flushPromises();
  expect(view.text()).toContain("demo.txt");
  expect(view.text()).not.toContain("previous.txt");
  view.unmount();
});
it("filters both cleanup modes at three days without carrying a selection across modes",async()=>{
 const rows=[
 {entry:1,relative:"old.tmp",bytes:7,kind:"low",idle_seconds:31*86400,created_seconds:32*86400},
 {entry:2,relative:"new.log",bytes:2,kind:"recent",idle_seconds:86400,created_seconds:3*86400},
 {entry:3,relative:"middle.log",bytes:4,kind:"review",idle_seconds:3*86400+1,created_seconds:8*86400},
 {entry:4,relative:"unknown.log",bytes:1,kind:"review",idle_seconds:null,created_seconds:null}];
 mock.mockImplementation(async(name)=>({snapshot:init,scans:[summary],results:[row],cleanup_records:{rules:[],holds:[]},cleanup_pick:{number:4,rows}})[name as string]);
 const v=mount(App);
 await flushPromises();
 await v.get("[data-cleanup]").trigger("click");await flushPromises()
 await v.get("[data-preview]").trigger("click");await flushPromises()
 const range=v.get('select[aria-label="时间范围"]');
 expect(v.findAll("[data-cleanup-entry]")).toHaveLength(1);
 await range.setValue("3");
 expect(v.findAll("[data-cleanup-entry]")).toHaveLength(2);
 await v.get("[data-cleanup-entry]").setValue(true);
 await v.findAll('nav[aria-label="清理时间依据"] button')[1].trigger("click");
 expect(v.text()).toContain("已选 0 项");
 await range.setValue("3");
 expect(v.findAll("[data-cleanup-entry]")).toHaveLength(1);
 expect(v.text()).toContain("new.log");
 await range.setValue("0");
 expect(v.findAll("[data-cleanup-entry]")).toHaveLength(4);
 v.unmount()
})
it("opens the AI scope dialog outside the hidden disk pane", async () => {
  mock.mockResolvedValueOnce(init).mockResolvedValueOnce([summary]).mockResolvedValueOnce([row]);
  const view = mount(App, { attachTo: document.body });
  try {
    await flushPromises();
    const modal = view.get('dialog[aria-labelledby="ai-scope-title"]').element as HTMLDialogElement;
    modal.showModal = () => { modal.open = true; };
    modal.close = () => { modal.open = false; };
    await view.get(".result-more summary").trigger("click");
    const open = view.findAll("button").find(b => b.text() === "AI 目录发现范围" && b.isVisible());
    await open!.trigger("click");
    expect(modal.open).toBe(true);
    expect(modal.closest('[style*="display: none"]')).toBeNull();
    modal.querySelector("button")!.click();
    expect(modal.open).toBe(false);
  } finally { view.unmount(); }
});
it("keeps multi-folder results compact and the disk illustration reachable", async () => {
  const ranges = Array.from({length:32},(_,i)=> "F盘-"+(i+1)+" · F:\\models\\dir"+i);
  mock.mockResolvedValueOnce(init).mockResolvedValueOnce([{...summary,ranges}]).mockResolvedValueOnce([row]);
  const view = mount(App);
  try {
    await flushPromises();
    expect(view.get(".result-summary").text()).toContain("F 盘 · 32 个目录");
    expect(view.get(".result-summary").text()).not.toContain("dir31");
    await view.get(".range-detail input").setValue("dir31");
    expect(view.findAll(".range-detail li")).toHaveLength(1);
    expect(view.find(".disk-entry").exists()).toBe(false);
    await view.findAll(".inv-tabs button").find(b=>b.text()==="磁盘扫描")!.trigger("click");
    expect(view.get(".inv-hero img").exists()).toBe(true);
  } finally { view.unmount(); }
});

it("selects the merged inventory, clears search after a scan and preserves individual history",async()=>{
 const store=useInventory()
 const c={...summary,id:1,ranges:["C:\\"],available:true}
 const d={...summary,id:2,ranges:["D:\\"],available:true}
 const both={...summary,id:-2,ranges:["C盘 · C:\\","D盘 · D:\\"],available:true}
 mock.mockResolvedValueOnce(init).mockResolvedValueOnce([c]).mockResolvedValueOnce([])
 await store.refresh()
 store.filter="old"
 mock.mockResolvedValueOnce({...init,sequence:init.sequence+1}).mockResolvedValueOnce([d,c,both]).mockResolvedValueOnce([])
 await store.refresh()
 expect(store.last?.id).toBe(-2)
 expect(store.history.map(r=>r.id)).toEqual([2,1])
 expect(store.filter).toBe("")
 expect(mock).toHaveBeenLastCalledWith("results",expect.objectContaining({id:-2,filter:""}))
 mock.mockResolvedValue([])
 await store.reopen(1)
 expect(store.archived).toBe(true)
 await store.reopen(null)
 expect(store.last?.id).toBe(-2)
})

it("keeps history in the rail and folds earlier and unsuccessful scans by drive", async () => {
  const scans = ["D", "C", "D", "C"].map((letter,i)=>({...summary,id:4-i,ranges:[letter+":\\"],available:true,status:i===3?"offline":"complete"}));
  mock.mockResolvedValueOnce(init).mockResolvedValueOnce(scans).mockResolvedValueOnce([row]);
  const view=mount(App);
  await flushPromises();
  expect(view.findAll("[data-history]")).toHaveLength(1);
  expect(view.find("main").text()).not.toContain("扫描历史");
  expect(view.get(".scan-change").text()).toContain("暂无对比");
  await view.get("aside [data-history]").trigger("click");
  expect(view.findAll(".history-list article>div .history-line")).toHaveLength(2);
  expect(view.findAll(".history-list details:not([open])")).toHaveLength(2);
  expect(view.get(".history-list").text()).toContain("未完成的扫描");
  view.unmount();
});
it("only queries directory changes on demand and keeps a removed directory visible",async()=>{
  mock.mockResolvedValueOnce(init).mockResolvedValueOnce([{...summary,available:true,change:{added:1,removed:1,resized:0,delta:-12}}]).mockResolvedValueOnce([row]);
  const view=mount(App);
  await flushPromises();
  expect(mock.mock.calls.some(([op])=>op==="directory_changes")).toBe(false);
  mock.mockResolvedValueOnce([["old",-25],["new",13]]);
  await view.get(".scan-change button").trigger("click");
  await flushPromises();
  expect(mock).toHaveBeenLastCalledWith("directory_changes",{id:1,root:""});
  expect(view.get(".change-body").text()).toContain("−25 B");
  expect(view.get(".change-body").text()).toContain("+13 B");
  view.unmount();
});

it("never substitutes a combined or partial scan as a per-drive baseline",async()=>{
 const change={added:1,removed:0,resized:1,delta:300};
 const rows=[
  {...summary,id:-3,ranges:["C盘 · C:\\","D盘 · D:\\"],status:"partial",available:true},
  {...summary,id:3,ranges:["C:\\"],status:"partial",available:true,change},
  {...summary,id:2,ranges:["C盘-1 · C:\\","D盘-2 · D:\\"],available:true,change}
 ];
 mock.mockResolvedValueOnce(init).mockResolvedValueOnce(rows).mockResolvedValueOnce([row]);
 const view=mount(App);
 await flushPromises();
 expect(view.findAll(".scan-change")).toHaveLength(2);
 expect(view.get(".scan-change").text()).toContain("暂无对比");
 mock.mockResolvedValueOnce([["C盘-1",200],["D盘-2",100]]);
 await view.get(".scan-change button").trigger("click");
 await flushPromises();
 expect(view.get(".change-body").text()).toContain("+100 B");
 expect(view.get(".change-body").text()).not.toContain("C盘-1");
 mock.mockRejectedValueOnce(new Error("expired"));
 await view.get(".change-body button").trigger("click");
 await flushPromises();
 expect(view.get(".change-body").text()).toContain("已过期");
 view.unmount();
});

it("keeps patrol visible in saved folders and only enables it with usable folders", async () => {
  let enabled = false, sequence = 1;
  mock.mockImplementation(async (op, args) => {
    if (op === "snapshot") return { ...init, sequence, patrol_enabled: enabled };
    if (op === "scans") return [];
    if (op === "scan_choices") return args.action.kind === "add" ? [{ id: Array(16).fill(1), label: "D:/Work" }] : [];
    if (op === "patrol") {
      enabled = args.action.kind === "enable";
      sequence++;
      return { rows: [], choices: [{label:"D:/Work"}], plan: { alerts: enabled, root: null } };
    }
  });
  const view = mount(App);
  try {
    await flushPromises();
    await view.get("[data-monitor]").trigger("click");
    const selector = '[role="switch"][aria-label="自动巡检"]';
    expect(view.find(selector).exists()).toBe(false);
    await view.get("[data-files]").trigger("click");
    await view.get("[data-folder-scope]").trigger("click");
    await new Promise(resolve => setTimeout(resolve, 10));
    await flushPromises();
    const toggle = view.get("[data-scan-choices] " + selector);
    expect(toggle.attributes("disabled")).toBeDefined();
    await view.get("[data-add-folder]").trigger("click");
    await flushPromises();
    expect(toggle.attributes("disabled")).toBeUndefined();
    expect(toggle.attributes("aria-checked")).toBe("false");
    await toggle.trigger("click");
    await flushPromises();
    expect(view.find("[data-arm]").exists()).toBe(false);
    expect(toggle.attributes("aria-checked")).toBe("true");
    await toggle.trigger("click");
    await flushPromises();
    expect(toggle.attributes("aria-checked")).toBe("false");
    await view.findAll(".choice button").find(b => b.text() === "移除")!.trigger("click");
    await flushPromises();
    expect(toggle.attributes("disabled")).toBeDefined();
    expect(mock.mock.calls.filter(([op]) => op === "patrol").map(([,args]) => args.action.kind)).toEqual(["enable", "stop"]);
  } finally {
    view.unmount();
  }
});

it.each([
  ["running", false, "正在后台整理旧盘点索引"],
  ["running", true, "旧索引整理已暂停"],
  ["deferred", false, "下次启动时会重试"],
] as const)("shows non-blocking inventory maintenance %s (paused=%s)", async (phase, paused, text) => {
  mock.mockImplementation(async op => {
    if (op === "snapshot") return { ...init, inventory_maintenance: phase, paused };
    if (op === "scans") return [];
  });
  const view = mount(App);
  try {
    await flushPromises();
    expect(view.get(".inventory-reminders [role=status]").text()).toContain(text);
    expect(view.find('[role="dialog"]').exists()).toBe(false);
    if (!paused) {
      const scan = view.findAll("button").find(b => b.text().includes("选目录并扫描一次"));
      expect(scan?.exists()).toBe(true);
      expect(scan!.attributes("disabled")).toBeUndefined();
    }
  } finally { view.unmount(); }
});

it("routes a tray or notification activation to the patrol report without enabling it", async () => {
  mock.mockImplementation(async (op) => {
    if (op === "snapshot") return {...init,patrol_enabled:true,capacity_notice:"D 盘容量紧张"};
    if (op === "scans") return [];
    if (op === "patrol") return {choices:[],rows:[],plan:{roots:[],alerts:true,volumes:[]}};
  });
  const view=mount(App);
  try {
    await flushPromises();
    window.dispatchEvent(new Event("wumode-patrol"));
    await flushPromises();
    expect(view.get("[data-patrol-title]").text()).toContain("自动巡检");
    expect(view.text()).toContain("D 盘容量紧张");
    expect(mock.mock.calls.filter(([op])=>op==="patrol").map(([,args])=>args.action.kind)).toEqual(["read"]);
  } finally {view.unmount();}
});

it("selects just one compact drive and reports its own scan time",async()=>{
 const started=Math.floor(Date.now()/1000);
 const c={...summary,id:1,ranges:["C:\\"],available:true,started:started-8*86400}
 const d={...summary,id:2,ranges:["D:\\"],available:true,started}
 const both={...summary,id:-2,ranges:["C盘 · C:\\","D盘 · D:\\"],available:true,started}
 mock.mockImplementation(async op=>op==="snapshot"?init:op==="scans"?[d,c,both]:[]);
 const v=mount(App);
 try {
   await flushPromises();
   const buttons=v.findAll(".drive-history button");
   expect(buttons.map(b=>b.text())).toEqual(["全部","C:","D:"]);
   expect(buttons[1].attributes("title")).toContain("已超过一周");
   for(const i of [1,2,0]){
     await buttons[i].trigger("click"); await flushPromises();
     expect(v.findAll('.drive-history [aria-pressed=true]').map(b=>b.text())).toEqual([buttons[i].text()]);
     expect(useInventory().mapDirs).toEqual(i?[i===1?"C盘":"D盘"]:[]);
     expect(v.get(".inventory-view header").text()).toContain(i===1?"C盘":i===2?"D盘":"最近更新");
   }
 }finally{v.unmount()}
});
