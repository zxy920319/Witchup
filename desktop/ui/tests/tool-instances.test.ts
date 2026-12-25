// @vitest-environment jsdom
import { expect, it, vi } from "vitest";
import { mount, flushPromises } from "@vue/test-utils";
import { invoke } from "@tauri-apps/api/core";
import ToolInstances from "../src/ToolInstances.vue";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
const call = vi.mocked(invoke);
const props = { tools: { codex: "Codex", dsh: "DSH" } };
const snapshot = {
  project: "project-x",
  refreshed: false,
  items: [
    {
      request: "first",
      agent: "codex",
      key: "A-1",
      phase: "paused",
      profileChanged: true,
    },
    {
      request: "second",
      agent: "dsh",
      key: "B-2",
      phase: "unknown",
      pendingReceipt: true,
    },
  ],
};

it("reads only on demand, filters locally and clears details on denial", async () => {
  const v = mount(ToolInstances, { props });
  expect(call).not.toHaveBeenCalled();
  call.mockResolvedValueOnce(snapshot).mockResolvedValueOnce(null);
  await v.find("button").trigger("click");
  await flushPromises();
  expect(call).toHaveBeenCalledWith("tool_instances", { refresh: false });
  expect(v.text()).toContain("版本已变");
  expect(v.text()).toContain("未知，未探测账号");
  await v.find("select").setValue("dsh");
  expect(v.text()).not.toContain("A-1");
  expect(v.text()).toContain("B-2");
  expect(v.text()).toContain("待上报");
  expect(call).toHaveBeenCalledTimes(1);
  await v.findAll("button")[1].trigger("click");
  await flushPromises();
  expect(call).toHaveBeenLastCalledWith("tool_instances", { refresh: true });
  expect(v.text()).not.toContain("B-2");
  expect(v.text()).not.toContain("project-x");
  expect(v.text()).toContain("没有有效的开发授权");
  v.unmount();
});

it("discards a late reply when the panel has been closed", async () => {
  const v = mount(ToolInstances, { props });
  let finish!: (r: typeof snapshot) => void;
  call.mockReturnValueOnce(
    new Promise((resolve) => {
      finish = resolve;
    }),
  );
  await v.find("button").trigger("click");
  await v.find("details").trigger("toggle");
  finish(snapshot);
  await flushPromises();
  expect(v.text()).not.toContain("project-x");
  v.unmount();
});
