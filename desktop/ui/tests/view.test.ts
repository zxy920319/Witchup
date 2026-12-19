// @vitest-environment jsdom
import { beforeEach, expect, it, vi } from "vitest";
import { mount, flushPromises } from "@vue/test-utils";
import { createPinia, setActivePinia } from "pinia";
import { invoke } from "@tauri-apps/api/core";
import App from "../src/App.vue";
import { useInventory } from "../src/inventory";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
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
  });
});
it("can cancel while a scan is already running", async () => {
  mock.mockResolvedValueOnce({ ...init, busy: true }).mockResolvedValueOnce([]);
  const view = mount(App);
  await flushPromises();
  mock
    .mockResolvedValueOnce(null)
    .mockResolvedValueOnce({ ...init, sequence: 2 })
    .mockResolvedValueOnce([{ ...summary, status: "cancelled" }]);
  await view.get("header button").trigger("click");
  await flushPromises();
  expect(mock).toHaveBeenCalledWith("cancel");
  expect(view.text()).toContain("选择文件夹");
  view.unmount();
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
it("filters model candidates before pagination and labels filename precision", async () => {
  const store = useInventory();
  store.models = true;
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

it("drills into a literal folder, returns and combines file filters", async () => {
  mock
    .mockResolvedValueOnce(init)
    .mockResolvedValueOnce([summary])
    .mockResolvedValueOnce([row]);
  const view = mount(App);
  await flushPromises();
  const parent = [{ name: "a%\\", bytes: 1024, files: 1, total: 2048 }];
  mock.mockResolvedValueOnce(parent);
  await view.get("[data-folders]").trigger("click");
  await flushPromises();
  expect(view.text()).toContain("50.0%");
  mock.mockResolvedValueOnce([{ ...parent[0], name: "", total: 1024 }]);
  await view.get("[data-child]").trigger("click");
  await flushPromises();
  expect(mock).toHaveBeenLastCalledWith("folders", {
    id: 1,
    prefix: "a%\\",
    offset: 0,
  });
  expect(view.text()).toContain("本层直属文件");
  mock.mockResolvedValueOnce(parent);
  await view.get("section .tools button").trigger("click");
  await flushPromises();
  expect(mock).toHaveBeenLastCalledWith("folders", {
    id: 1,
    prefix: "",
    offset: 0,
  });
  await view.get("nav button").trigger("click");
  mock.mockResolvedValue([]);
  await view.get("[data-duplicates]").setValue(true);
  await flushPromises();
  useInventory().models = true;
  await flushPromises();
  expect(mock).toHaveBeenLastCalledWith("results", {
    id: 1,
    models: true,
    duplicateMin: 0,
    offset: 0,
    filter: "",
  });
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
  view.get("dialog").element.showModal = vi.fn();
  await view.get("[data-tasks]").trigger("click");
  await flushPromises();
  expect(mock.mock.calls.map(([n]) => n)).toEqual([
    "snapshot",
    "scans",
    "recent_tasks",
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
  await view.get("[data-open-answer]").trigger("click");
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
it("sends only snapshot and entry identifiers for file location", async () => {
  mock
    .mockResolvedValueOnce(init)
    .mockResolvedValueOnce([summary])
    .mockResolvedValueOnce([{ ...row, entry: 42 }])
    .mockRejectedValueOnce(new Error("internal"));
  const v = mount(App);
  await flushPromises();
  expect(v.text()).toContain("来源未知");
  await v.get("details button").trigger("click");
  await flushPromises();
  expect(mock).toHaveBeenLastCalledWith("locate", { id: 1, entry: 42 });
  expect(v.text()).toContain("无法定位");
  expect(v.text()).not.toContain("internal");
  v.unmount();
});
it("requests native staging without paths and renders the verified receipt", async () => {
  mock
    .mockResolvedValueOnce(init)
    .mockResolvedValueOnce([])
    .mockResolvedValueOnce(undefined)
    .mockResolvedValueOnce({
      ...init,
      sequence: 2,
      copy: { phase: "verified", files: 3, bytes: 15, copied: 2, rechecked: 1 },
    })
    .mockResolvedValueOnce([]);
  const v = mount(App);
  await flushPromises();
  await v.get("[data-staging]").trigger("click");
  await v.get("header button").trigger("click");
  await flushPromises();
  expect(mock).toHaveBeenCalledWith("stage_copy");
  expect(v.text()).toContain("新复制 2 个，复核已有 1 个");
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
    { entry: 1, relative: "one.tmp", kind: "low", bytes: 12 },
    { entry: 2, relative: "two.log", kind: "review", bytes: 5 },
  ];
  mock.mockImplementation(
    async (name) =>
      ({
        snapshot: init,
        scans: [summary],
        results: [row],
        cleanup_records: records,
        cleanup_pick: { number: 4, rows },
        cleanup_hold: [2],
      })[name as string],
  );
  const v = mount(App);
  await flushPromises();
  await v.get("[data-cleanup]").trigger("click");
  await flushPromises();
  await v.get("[data-preview]").trigger("click");
  await flushPromises();
  expect(v.text()).toContain("已选 0 项");
  const inputs = v.findAll("main label input");
  await inputs[0].setValue(true);
  await inputs[1].setValue(true);
  await inputs[0].setValue(false);
  expect(v.text()).toContain("已选 1 项 · 5 字节");
  await v.get("main section button").trigger("click");
  await flushPromises();
  expect(mock).toHaveBeenCalledWith("cleanup_hold", {
    number: 4,
    entries: [2],
  });
  expect(v.text()).toContain("未确认 · two.log");
  expect(v.findAll("main label input")).toHaveLength(0);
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
      card: { phase: "review", native: true, request: "d", ticket: "T4" },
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
