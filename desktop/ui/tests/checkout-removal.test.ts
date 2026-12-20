// @vitest-environment jsdom
import { it, expect, vi, afterEach } from "vitest";
import { mount, flushPromises } from "@vue/test-utils";
import { invoke } from "@tauri-apps/api/core";
import CheckoutRemoval from "../src/CheckoutRemoval.vue";
vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
const call = vi.mocked(invoke);
const job = {
  key: "execution:0",
  ticket: "TEST-1",
  description: "task → main",
  automatic: false,
  phase: "ready",
};
afterEach(() => {
  vi.useRealTimers();
  call.mockReset();
});
it("requires confirmation and keeps manual removal independent", async () => {
  call.mockResolvedValue(job);
  const v = mount(CheckoutRemoval, { props: { cursor: [1] } });
  await flushPromises();
  expect(v.text()).toContain("task → main");
  await v.get("input").trigger("click");
  await flushPromises();
  expect(call).toHaveBeenLastCalledWith("checkout_removal", {
    cursor: [1],
    action: "enable",
    key: job.key,
  });
  expect(v.get("input").element.checked).toBe(false);
  call.mockResolvedValueOnce({ ...job, phase: "removed" });
  await v.get("button").trigger("click");
  await flushPromises();
  expect(call).toHaveBeenLastCalledWith("checkout_removal", {
    cursor: [1],
    action: "manual",
    key: job.key,
  });
  expect(v.text()).toContain("已删除");
  expect(v.find("input").exists()).toBe(false);
  v.unmount();
});
it("cancels while checking and ignores late replies", async () => {
  vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
  let resolve!: (x: unknown) => void;
  call
    .mockResolvedValueOnce({ ...job, automatic: true })
    .mockReturnValueOnce(new Promise((r) => (resolve = r)))
    .mockResolvedValue({ ...job, key: "execution:1" });
  const v = mount(CheckoutRemoval, { props: { cursor: [1] } });
  await flushPromises();
  await vi.advanceTimersByTimeAsync(15000);
  expect(call).toHaveBeenLastCalledWith("checkout_removal", {
    cursor: [1],
    action: "read",
    key: job.key,
  });
  await v.get("input").trigger("click");
  await flushPromises();
  expect(call).toHaveBeenLastCalledWith("checkout_removal", {
    cursor: [1],
    action: "disable",
    key: job.key,
  });
  resolve({ ...job, automatic: true });
  await flushPromises();
  expect(v.get("input").element.checked).toBe(false);
  v.unmount();
});
it.each(["protected", "deleting"])("never retries %s", async (phase) => {
  call.mockResolvedValue({ ...job, phase });
  const v = mount(CheckoutRemoval, { props: { cursor: [1] } });
  await flushPromises();
  expect(v.find("input").exists()).toBe(false);
  expect(v.text()).not.toContain("已删除");
  v.unmount();
});
