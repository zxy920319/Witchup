// @vitest-environment jsdom
import { beforeEach, expect, it, vi } from "vitest";
import { mount, flushPromises } from "@vue/test-utils";
import { createPinia, setActivePinia } from "pinia";
import { invoke } from "@tauri-apps/api/core";
import App from "../src/App.vue";
import { useInventory } from "../src/inventory";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn(), Channel: class {} }));
const mock = vi.mocked(invoke);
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
    await view.findAll("aside button")[2].trigger("click");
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
    const jump = view.get(".storage button.outline");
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
    await view.findAll("aside button")[3].trigger("click");
    await flushPromises();
    expect(view.get("aside [role=alert]").text()).toContain("停止未确认");
    expect(view.find("figure").exists()).toBe(false);
    await view.findAll("aside button")[3].trigger("click");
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
it("refreshes after a scan and navigates to local history", async () => {
  mock
    .mockResolvedValueOnce(init)
    .mockResolvedValueOnce([summary])
    .mockResolvedValueOnce([row]);
  const view = mount(App);
  await flushPromises();
  expect(view.text()).toContain("demo.txt");
  expect(view.text()).toContain("未知");
  await view.findAll("aside button")[1].trigger("click");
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
    await view.findAll("aside button")[1].trigger("click");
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
  expect(view.text()).toContain("1 项内容变化");
  expect(view.text()).toContain("3 项未核对内容");
  view.unmount();
});
it("keeps stale pages out when a filter changes", async () => {
  const store = useInventory();
  store.history = [summary];
  let resolve: (rows: unknown[]) => void;
  mock.mockImplementationOnce(() => new Promise((r) => (resolve = r)));
  const earlier = store.load();
  store.filter = "new";
  mock.mockResolvedValueOnce([{ ...row, path: "new.txt" }]);
  await store.load();
  resolve!([row]);
  await earlier;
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
    hash: true,
    reconcile: true,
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
    hash: true,
    reconcile: true,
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
  expect(view.text()).toContain("选择文件夹");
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
