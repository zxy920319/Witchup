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
      project: "project-x",
      agent: "codex",
      key: "A-1",
      phase: "paused",
      profileChanged: true,
    },
    {
      request: "second",
      project: "project-x",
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

it("filters two projects using the same tool and drops the remote project offline", async () => {
  const v = mount(ToolInstances, { props });
  call
    .mockResolvedValueOnce({
      ...snapshot,
      refreshed: true,
      items: [
        snapshot.items[0],
        { ...snapshot.items[1], agent: "codex", project: "project-y" },
      ],
    })
    .mockResolvedValueOnce(snapshot);
  await v.findAll("button")[1].trigger("click");
  await flushPromises();
  await v.find('[aria-label="按项目筛选实例"]').setValue("project-y");
  expect(v.text()).not.toContain("A-1");
  expect(v.text()).toContain("B-2");
  expect(v.text()).toContain("仅查看");
  await v.find("button").trigger("click");
  await flushPromises();
  expect(v.text()).not.toContain("project-y");
  expect(v.text()).toContain("A-1");
  v.unmount();
});

it("keeps local Hook events, prior receipts and dispatch observations separate", async () => {
  const v = mount(ToolInstances, { props });
  const item = snapshot.items[0];
  call.mockResolvedValueOnce({
    ...snapshot,
    refreshed: true,
    items: [
      {
        ...item,
        hooksDisabled: true,
        activity: { observed: 0, receipt: 0, pending: 0 },
      },
      {
        ...item,
        request: "receipt",
        activity: { observed: 2, receipt: 1, pending: 3 },
      },
    ],
  });
  await v.findAll("button")[1].trigger("click");
  await flushPromises();
  const [empty, pending] = v.findAll("article");
  expect(empty.text()).toContain("启动已禁用 Hook");
  expect(empty.text()).toContain("未收到事件");
  expect(empty.text()).not.toContain("Hub 最近确认");
  expect(pending.text()).toContain("最近收到事件");
  expect(pending.text()).toContain("3 条待确认");
  expect(pending.text()).toContain("Hub 最近确认");
  expect(pending.text()).toContain("未见待补回执");
  expect(pending.text()).toContain("无唯一匹配");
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
