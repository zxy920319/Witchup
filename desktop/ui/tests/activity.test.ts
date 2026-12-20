// @vitest-environment jsdom
import { it, expect, vi, afterEach } from "vitest";
import { mount, flushPromises } from "@vue/test-utils";
import { invoke } from "@tauri-apps/api/core";
import Activity from "../src/Activity.vue";
vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
afterEach(() => vi.useRealTimers());
it("history does not start observation and revoked reads never update the view", async () => {
  vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
  const v = mount(Activity, {
    props: { id: 5, files: [{ entry: 8, category: "model", path: "a.gguf" }] },
  });
  const call = vi.mocked(invoke);
  expect(call).not.toHaveBeenCalled();
  const history = {
    first: null,
    last: null,
    starts: 0,
    gaps: 1,
    recent: [[10, null]],
  };
  let finish!: () => void;
  call
    .mockResolvedValueOnce(history)
    .mockResolvedValueOnce(7)
    .mockResolvedValueOnce(history)
    .mockReturnValueOnce(
      new Promise((resolve) => {
        finish = () => resolve({ ...history, starts: 99 });
      }),
    );
  await v.get("select").setValue("8");
  await flushPromises();
  expect(call).toHaveBeenCalledTimes(1);
  expect(call).toHaveBeenCalledWith("activity_history", { entry: 8, id: 5 });
  expect(v.text()).toContain("未知");
  await v.get("[data-observe]").trigger("click");
  await flushPromises();
  expect(call).toHaveBeenLastCalledWith("sample_activity", { generation: 7 });
  await vi.advanceTimersByTimeAsync(3001);
  await v.get("[data-stop-activity]").trigger("click");
  finish();
  await flushPromises();
  expect(v.text()).not.toContain("99 次");
  await vi.advanceTimersByTimeAsync(90000);
  expect(call).toHaveBeenLastCalledWith("stop_activity");
  v.unmount();
});
