// @vitest-environment jsdom
import { mount } from "@vue/test-utils";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { invoke } from "@tauri-apps/api/core";
import SpaceMap from "../src/SpaceMap.vue";
vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
const call = vi.mocked(invoke);
const props = {
  id: 1,
  filter: "",
  modelsOnly: false,
  size: (n: number) => n + " B",
};
const folder = { name: "数据%_", folder: true, bytes: 5, total: 10, files: 1 };
const file = { ...folder, folder: false, name: "a.gguf", total: 5 };
beforeEach(() => {
  vi.useFakeTimers();
  call.mockReset();
  vi.spyOn(window, "scrollTo").mockImplementation(() => {});
});
afterEach(() => {
  vi.restoreAllMocks();
  vi.useRealTimers();
});
it("reads on demand, drills down and restores the original page and focus", async () => {
  const v = mount(SpaceMap, { props, attachTo: document.body });
  call
    .mockResolvedValueOnce(
      Array.from({ length: 51 }, (_, i) => ({ ...file, name: String(i) })),
    )
    .mockResolvedValueOnce([folder])
    .mockResolvedValueOnce([file])
    .mockResolvedValueOnce([folder]);
  expect(call).not.toHaveBeenCalled();
  await v.get("[data-space]").trigger("click");
  await vi.advanceTimersByTimeAsync(200);
  expect(v.findAll("li")).toHaveLength(50);
  await v.get("footer button:last-child").trigger("click");
  await vi.advanceTimersByTimeAsync(200);
  expect(v.text()).toContain("50.0%");
  await v.get("[data-index]").trigger("click");
  await vi.advanceTimersByTimeAsync(200);
  expect(call).toHaveBeenLastCalledWith("space_map", {
    id: 1,
    prefix: folder.name,
    filter: "",
    modelsOnly: false,
    offset: 0,
  });
  expect(v.text()).toContain(file.name);
  await v.get("[data-up]").trigger("click");
  await vi.advanceTimersByTimeAsync(200);
  expect(document.activeElement).toBe(v.get("[data-index]").element);
  expect(call).toHaveBeenLastCalledWith(
    "space_map",
    expect.objectContaining({ prefix: "", offset: 50 }),
  );
  v.unmount();
});
it("drops a pending directory result on scope change, then retries a stalled read", async () => {
  const v = mount(SpaceMap, { props });
  let done!: (rows: unknown[]) => void;
  call
    .mockResolvedValueOnce([folder])
    .mockImplementationOnce(() => new Promise((r) => (done = r)))
    .mockImplementationOnce(() => new Promise(() => {}))
    .mockResolvedValueOnce([{ ...file, bytes: 0, total: 0 }]);
  await v.get("[data-space]").trigger("click");
  await vi.advanceTimersByTimeAsync(200);
  await v.get("[data-index]").trigger("click");
  await vi.advanceTimersByTimeAsync(200);
  await v.setProps({ id: 2, filter: "gguf", modelsOnly: true });
  done([folder]);
  await vi.advanceTimersByTimeAsync(6300);
  expect(v.text()).not.toContain(folder.name);
  expect(call).toHaveBeenLastCalledWith("space_map", {
    id: 2,
    prefix: "",
    filter: "gguf",
    modelsOnly: true,
    offset: 0,
  });
  await v.get("[role=alert] button").trigger("click");
  await vi.advanceTimersByTimeAsync(200);
  expect(v.text()).toContain("0.0%");
  expect(v.text()).not.toContain("NaN");
  v.unmount();
});

it("returns to the cached treemap and invalidates on a new scan", async () => {
  const MapView = (await import("../src/ScanTreemap.vue")).default;
  call
    .mockResolvedValueOnce([folder])
    .mockResolvedValueOnce([file])
    .mockResolvedValueOnce([]);
  const v = mount(MapView, {
    props: { id: 1, size: (n: number | null) => String(n) },
  });
  await vi.advanceTimersByTimeAsync(1);
  await v.get(".canvas button").trigger("click");
  await vi.advanceTimersByTimeAsync(1);
  await v.get(".inv-bar button").trigger("click");
  await vi.advanceTimersByTimeAsync(1);
  expect(call).toHaveBeenCalledTimes(2);
  expect(v.text()).toContain(folder.name);
  await v.setProps({ id: 2 });
  await vi.advanceTimersByTimeAsync(1);
  expect(call).toHaveBeenCalledTimes(3);
  expect(v.text()).not.toContain(folder.name);
  v.unmount();
});
