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
