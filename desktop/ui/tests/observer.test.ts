// @vitest-environment jsdom
import { it, expect, vi } from "vitest";
import { mount, flushPromises } from "@vue/test-utils";
import { invoke } from "@tauri-apps/api/core";
import Observer from "../src/Observer.vue";
vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
it("stops pending poll, clears results and ignores stale reply", async () => {
  vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
  const call = vi.mocked(invoke).mockResolvedValue(undefined);
  const v = mount(Observer);
  expect(call).not.toHaveBeenCalled();
  const reading = {
    project: "sample",
    scan: 1,
    at: 1,
    files: 4,
    bytes: 5,
    partial: true,
    change: null,
    ttl: 100,
  };
  let resolve!: (x: unknown) => void;
  call
    .mockResolvedValueOnce({
      choices: [
        { name: "same", token: "x" },
        { name: "same", token: "y" },
      ],
    })
    .mockResolvedValueOnce({ reading })
    .mockImplementationOnce(
      () =>
        new Promise((r) => {
          resolve = r;
        }),
    );
  await v.get("[data-list]").trigger("click");
  await flushPromises();
  await v.findAll("[data-project]")[1].trigger("click");
  await flushPromises();
  expect(v.text()).toContain("sample");
  await vi.advanceTimersByTimeAsync(5000);
  expect(call).toHaveBeenLastCalledWith("observe_local", {
    request: { action: "vault.summary", token: "y" },
  });
  await v.get("[data-stop]").trigger("click");
  resolve({ reading });
  await flushPromises();
  await vi.advanceTimersByTimeAsync(120000);
  expect(v.text()).not.toContain("sample");
  expect(call).toHaveBeenCalledTimes(4);
  v.unmount();
  vi.useRealTimers();
});
it("requests no Home data until opted in and clears it on a source switch", async () => {
  const call = vi.mocked(invoke).mockReset().mockResolvedValue(undefined);
  const v = mount(Observer);
  await v.get("button").trigger("click");
  expect(call).toHaveBeenLastCalledWith("stop_observing");
  await v.get("textarea").setValue("sample");
  call
    .mockResolvedValueOnce({ choices: [{ token: "unique", name: "test" }] })
    .mockResolvedValueOnce({
      home: {
        project: "demo",
        sensor: "sensor.test",
        count: 0,
        recent: false,
        latest: null,
      },
    });
  await v.get("[data-open]").trigger("click");
  await flushPromises();
  expect(call).toHaveBeenLastCalledWith("observe_local", {
    request: { action: "home.open", cpu: false, input: "sample" },
  });
  await v.get("[data-project]").trigger("click");
  await flushPromises();
  expect(v.text()).toContain("样本不足");
  expect(v.text()).toContain("sensor.test");
  await v.get("button").trigger("click");
  expect(v.text()).not.toContain("sensor.test");
  expect(call).toHaveBeenLastCalledWith("stop_observing");
  v.unmount();
});
