// @vitest-environment jsdom
import { mount } from "@vue/test-utils";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { createPinia, setActivePinia } from "pinia";
import { invoke } from "@tauri-apps/api/core";
import MapView from "../src/ScanTreemap.vue";
import Details from "../src/SpaceDetails.vue";
import { useInventory } from "../src/inventory";
vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
const call = vi.mocked(invoke);
const props = { id: 1, size: (n: number | null) => String(n), ranking: true };
const folder = {
  name: "数据%_",
  folder: true,
  bytes: 5,
  total: 10,
  files: 1,
  items: 2,
};
const file = { ...folder, folder: false, name: "a.gguf", total: 5, items: 1 };
const tick = () => vi.advanceTimersByTimeAsync(200);
beforeEach(() => {
  setActivePinia(createPinia());
  vi.useFakeTimers();
  call.mockReset().mockResolvedValue(undefined);
  Object.assign(HTMLDialogElement.prototype, {
    showModal: vi.fn(),
    close: vi.fn(),
  });
  vi.spyOn(window, "scrollTo").mockImplementation(() => {});
});
afterEach(() => {
  vi.restoreAllMocks();
  vi.useRealTimers();
});
it("uses a single prefix, restores the page, focus and scroll and opens remaining rows", async () => {
  const rows = Array.from({ length: 58 }, (_, i) => ({
    ...folder,
    name: "数据%_" + i,
    items: 58,
    total: 290,
  }));
  call
    .mockResolvedValueOnce(rows.slice(0, 51))
    .mockResolvedValueOnce(rows.slice(50))
    .mockResolvedValueOnce([file]);
  const v = mount(MapView, { props, attachTo: document.body });
  await tick();
  expect(v.get(".measures").text()).toContain("58");
  await v.get('[data-tile="12"]').trigger("click");
  expect(document.activeElement).toBe(v.get('[data-index="12"]').element);
  await v.get("footer button:last-child").trigger("click");
  await tick();
  expect(v.get("[data-index]").text()).toContain("数据%_50");
  await v.get("[data-index]").trigger("click");
  await tick();
  expect(useInventory().mapDirs).toEqual(["数据%_50"]);
  expect(call).toHaveBeenLastCalledWith("space_map", {
    prefix: "数据%_50",
    filter: "",
    modelsOnly: false,
    id: 1,
    offset: 0,
  });
  expect(v.text()).toContain("100.0%");
  await v.get("[data-up]").trigger("keydown", { key: "Backspace" });
  await tick();
  expect(document.activeElement).toBe(v.get("[data-index]").element);
  expect(v.get("[data-index]").text()).toContain("数据%_50");
  expect(window.scrollTo).toHaveBeenCalledWith(0, 0);
  expect(call).toHaveBeenCalledTimes(3);
  v.unmount();
});
it("discards stale requests, retries stalled reads, handles empty and zero byte results", async () => {
  let done!: (rows: unknown[]) => void;
  call
    .mockImplementationOnce(() => new Promise((r) => (done = r)))
    .mockImplementationOnce(() => new Promise(() => {}))
    .mockResolvedValueOnce([{ ...file, bytes: 0, total: 0 }])
    .mockResolvedValueOnce([]);
  const v = mount(MapView, { props });
  await tick();
  const s = useInventory();
  s.filter = "gguf";
  s.modelsOnly = true;
  s.history = [
    {
      id: 2,
      status: "complete",
      content_check: true,
    } as (typeof s.history)[number],
  ];
  await v.setProps({ id: 2 });
  await tick();
  done([folder]);
  await vi.advanceTimersByTimeAsync(16000);
  expect(v.text()).not.toContain(folder.name);
  expect(call).toHaveBeenLastCalledWith("space_map", {
    id: 2,
    prefix: "",
    filter: "gguf",
    modelsOnly: true,
    offset: 0,
  });
  expect(v.get("[role=alert]").text()).toContain("空间地图暂不可用");
  expect(v.get("[data-retry-map]").text()).toBe("重新读取");
  await v.get("[data-retry-map]").trigger("click");
  await tick();
  expect(v.text()).toContain(file.name);
  expect(v.text()).not.toContain("NaN");
  s.filter = "missing";
  await tick();
  expect(v.text()).toContain("没有匹配");
  v.unmount();
});
it("invalidates cached layers after rescanning and supports arrow keys", async () => {
  call
    .mockResolvedValueOnce([folder, { ...file, total: 10 }])
    .mockResolvedValueOnce([file])
    .mockResolvedValueOnce([]);
  const v = mount(MapView, { props, attachTo: document.body });
  await tick();
  await v.get(".canvas button").trigger("keydown", { key: "ArrowRight" });
  expect(document.activeElement).toBe(v.get('[data-tile="1"]').element);
  await v.get(".canvas button").trigger("click");
  await tick();
  await v.get("[data-up]").trigger("click");
  await tick();
  expect(call).toHaveBeenCalledTimes(2);
  await v.setProps({ id: 2 });
  await tick();
  expect(call).toHaveBeenCalledTimes(3);
  expect(v.text()).not.toContain(folder.name);
  v.unmount();
});
const details = {
  ...props,
  path: "demo\\target",
  folder: true,
  bytes: 12,
  ask: true,
};
const choices = [
  { id: "a", label: "Codex" },
  { id: "b", label: "Ollama" },
];
const cached = {
  model: "Codex",
  generated: 123456,
  stale: true,
  answer: {
    decision: "构建输出",
    limits: "需重建",
    evidence: "debug",
    next: "先核对",
  },
};
it("restores analysis, switches locally, preserves it on failure and replaces only on success", async () => {
  call
    .mockResolvedValueOnce({ choices, cached })
    .mockRejectedValueOnce("denied")
    .mockResolvedValueOnce({
      ...cached,
      model: "Ollama",
      stale: false,
      answer: { ...cached.answer, decision: "更新结果" },
    });
  const v = mount(Details, { props: details });
  await tick();
  expect(call).toHaveBeenCalledTimes(1);
  expect(v.text()).toContain("构建输出");
  expect(v.text()).toContain("扫描信息已变化");
  await v.get("select").setValue("b");
  expect(call).toHaveBeenCalledTimes(1);
  await v.get(".tools button").trigger("click");
  await tick();
  expect(call).toHaveBeenLastCalledWith("explain_space", {
    id: 1,
    path: details.path,
    folder: true,
    choice: "b",
  });
  expect(v.text()).toContain("构建输出");
  await v.get(".tools button").trigger("click");
  await tick();
  expect(v.text()).toContain("更新结果");
  expect(v.text()).not.toContain("扫描信息已变化");
  v.unmount();
  call.mockResolvedValueOnce({ choices, cached: null });
  const next = mount(Details, { props: details });
  await tick();
  expect(next.get("select").element.value).toBe("b");
  expect(next.get('button[aria-label="这是什么"]').attributes("title")).toBe("这是什么");
  next.unmount();
  localStorage.clear();
});
it("offers settings only without a configured model and shows offline results", async () => {
  call.mockResolvedValueOnce({ choices: [], cached });
  const v = mount(Details, { props: details });
  await tick();
  expect(v.text()).toContain("构建输出");
  await v.get(".tools button").trigger("click");
  expect(v.emitted("settings")).toHaveLength(1);
  expect(call).toHaveBeenCalledTimes(1);
  v.unmount();
});
it("passes only scoped candidates into cleanup with no default picks or permanent action", async () => {
  const v = mount(Details, {
    props: { ...props, path: "A", folder: true, bytes: 5, ask: false },
  });
  call
    .mockResolvedValueOnce({
      number: 7,
      rows: [
        {
          relative: "A\\a.tmp",
          entry: 11,
          bytes: 5,
          allocated: 8,
          kind: "low",
        },
      ],
    })
    .mockResolvedValueOnce({ rules: [], holds: [] });
  await v.get(".tools button:last-child").trigger("click");
  await tick();
  await v.get("[data-review]").trigger("click");
  await tick();
  expect(v.findAll("[data-cleanup-entry]")).toHaveLength(1);
  expect(v.get("[data-hold]").attributes("disabled")).toBeDefined();
  await v.get("[data-cleanup-entry]").setValue(true);
  expect(v.get("[data-hold]").attributes("disabled")).toBeUndefined();
  expect(v.text()).not.toContain("永久清除");
  expect(v.text()).toContain("预计释放 0 字节");
  expect(call.mock.calls.map(([c]) => c)).not.toContain("cleanup_hold");
  call.mockResolvedValueOnce(undefined);
  v.unmount();
  expect(call).toHaveBeenLastCalledWith("cleanup_discard", { number: 7 });
});

it("opens a reviewed request for a selected catalog entry without forwarding its display path",async()=>{
 call.mockResolvedValueOnce({choices,cached:null}).mockResolvedValueOnce(cached)
 const view=mount(Details,{props:{...details,path:":group:3",label:"private display name",ask:true}})
 await tick()
 expect(call).toHaveBeenCalledWith("explain_space",{id:1,path:":group:3",folder:true,choice:expect.any(String)})
 expect(JSON.stringify(call.mock.calls)).not.toContain("private display name")
 expect(view.text()).toContain("构建输出")
 view.unmount()
})
