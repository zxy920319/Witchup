// @vitest-environment jsdom
import { beforeEach, expect, it, vi, afterEach } from "vitest";
import { mount, flushPromises } from "@vue/test-utils";
import { invoke } from "@tauri-apps/api/core";
import Processes from "../src/Processes.vue";
vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
const call = vi.mocked(invoke);
const view = (birth = "99999999999999999") => ({
  generation: 3,
  report: {
    ports_complete: false,
    rows: Array.from({ length: 42 }, (_, pid) => ({
      pid,
      birth,
      name: "sample",
      parent: null,
      ports: pid === 1 ? [3030] : [],
      known: pid === 4,
      reason: pid ? null : "host",
      memory: 0,
    })),
  },
});
beforeEach(() => {
  call.mockReset();
  vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
});
afterEach(() => vi.useRealTimers());
function open() {
  return mount(Processes, { props: { size: String } });
}
async function read(v: ReturnType<typeof open>, data = view()) {
  call.mockResolvedValueOnce(data);
  await v.get("[data-read-processes]").trigger("click");
  await flushPromises();
}
it("limits selections, invalidates recycled PIDs and clears on page change", async () => {
  const v = open();
  expect(call).not.toHaveBeenCalled();
  await read(v);
  const boxes = v.findAll("input[type=checkbox]");
  expect(boxes[0].element.hasAttribute("disabled")).toBe(true);
  for (const box of boxes.slice(1, 11)) await box.setValue(true);
  expect(boxes[11].element.hasAttribute("disabled")).toBe(true);
  const refreshed = view("2");
  refreshed.report.rows.splice(1, 11);
  await read(v, refreshed);
  expect(v.text()).not.toContain("3030");
  const disabled = () =>
    v.get("[data-stop-selected]").element.hasAttribute("disabled");
  expect(disabled()).toBe(true);
  await read(v, view("3"));
  await v.findAll("input[type=checkbox]")[1].setValue(true);
  await v.findAll("footer button")[1].trigger("click");
  expect(disabled()).toBe(true);
  v.unmount();
});
it("sends only exact IDs, preserves cancelled selection and reports outcome", async () => {
  const v = open();
  await read(v);
  await v.get("[data-filter]").setValue("3030");
  expect(v.findAll("tbody tr")).toHaveLength(1);
  await v.get("input[type=checkbox]").setValue(true);
  call.mockResolvedValueOnce({ changed: false });
  await v.get("[data-stop-selected]").trigger("click");
  await flushPromises();
  expect(call).toHaveBeenLastCalledWith("process_action", {
    generation: 3,
    action: { kind: "stop", targets: [{ pid: 1, birth: "99999999999999999" }] },
  });
  call.mockResolvedValueOnce({
    changed: true,
    results: [{ pid: 1, status: "exited" }],
  });
  await v.get("[data-stop-selected]").trigger("click");
  await flushPromises();
  expect(v.text()).toContain("已确认退出");
  expect(v.find("table").exists()).toBe(false);
  v.unmount();
});
it("expires metadata and discards late reads after leaving", async () => {
  const v = open();
  await read(v);
  await v.get("select").setValue("known");
  expect(v.findAll("tbody tr")).toHaveLength(1);
  await vi.advanceTimersByTimeAsync(60001);
  expect(v.find("table").exists()).toBe(false);
  expect(call).toHaveBeenLastCalledWith("close_processes");
  let release!: () => void;
  call.mockReturnValueOnce(
    new Promise((resolve) => {
      release = () => resolve(view());
    }),
  );
  await v.get("[data-read-processes]").trigger("click");
  v.unmount();
  release();
  await flushPromises();
  expect(call).toHaveBeenLastCalledWith("close_processes");
});
