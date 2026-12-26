// @vitest-environment jsdom
import { mount } from "@vue/test-utils";
import { describe, it, expect, vi } from "vitest";
import OverviewSessions from "../src/OverviewSessions.vue";

const timestamp = 1_780_000_000;
it("links a measured session to the selected local record only", async () => {
  const item = {...create(1),usage:{meter:"b".repeat(64),start:timestamp-10,end:timestamp,groups:[{category:"修复",tokens:120}],input:100,output:20,total:120,cached:80,reasoning:5,model:"gpt-5",partial:false}};
  const w = mount(OverviewSessions,{props:{...props,focusRef:item.ref,data:{scope:"local",items:[item]}}});
  expect(w.text()).toContain("修复 120");
  await w.get(".measure button").trigger("click");
  expect(w.emitted("meter")).toEqual([[item.usage.meter,item.ref]]);
  w.unmount();
});
const create = (i: number) => ({
  ref: "hub/" + i,
  project: i % 2 ? "example/app" : "example/cli",
  agent: i % 2 ? "codex" : "dsh",
  title: "等待答复",
  state: "waiting",
  device: i % 2 ? "laptop" : "pc",
  contact: timestamp - i,
  time: timestamp - 10 - i,
  source: "Hub",
  tickets: [],
  action: "等待用户答复",
  session: "s" + i,
});
const props = {
  data: {
    scope: "device",
    items: Array.from({ length: 25 }, (_, i) => create(i)),
  },
  project: "",
  focusRef: "",
  related: {},
};
describe("Recent sessions", () => {
  it("only sends the selected project and ticket to the authorized opener", async () => {
    const r = {
      ...create(1),
      board: true,
      projectId: "abc",
      tickets: ["def"],
      ticketLabels: ["DEMO-21"],
    };
    const v = mount(OverviewSessions, {
      props: { ...props, focusRef: r.ref, data: { scope: "a", items: [r] } },
    });
    const buttons = v.findAll(".board-links button");
    expect(buttons[1].text()).toBe("DEMO-21");
    for (const b of buttons) await b.trigger("click");
    expect(v.emitted("board")).toEqual([
      ["abc", ""],
      ["abc", "def"],
    ]);
    v.unmount();
  });
  it("filters by active scope and pages all data, including an off-screen child", async () => {
    const wrapper = mount(OverviewSessions, { props });
    expect(wrapper.findAll(".summary")).toHaveLength(5);
    await wrapper.get('[aria-label="会话条数"]').setValue("10");
    expect(wrapper.findAll(".summary")).toHaveLength(10);
    await wrapper.get('[aria-label="会话设备"]').setValue("pc");
    expect(wrapper.text()).toContain("0 / 13");
    await wrapper.get('[aria-label="会话 Agent"]').setValue("codex");
    expect(wrapper.text()).toContain("没有符合筛选");
    await wrapper.setProps({ focusRef: "hub/24" });
    expect(wrapper.findAll(".summary")).toHaveLength(5);
    expect(wrapper.text()).toContain("s24");
    expect(wrapper.text()).toContain("暂无已核实的工单");
    await wrapper.setProps({ project: "example/app" });
    expect(wrapper.text()).not.toContain("s24");
    expect(wrapper.text()).not.toContain("dsh");
    await wrapper.setProps({ data: { scope: "other", items: [] } });
    expect(wrapper.text()).not.toContain("example/app");
    expect(wrapper.text()).toContain("暂无可显示");
    wrapper.unmount();
  });
  it("shows measured zero separately from missing usage and links only matching commits", async () => {
    const first = {
      ...create(0),
      usage: {
        input: 0,
        output: 0,
        cached: null,
        reasoning: null,
        partial: true,
        model: "demo",
        groups: [],
        total: 0,
      },
      request: "request",
      key: "TASK-1",
      head: "abcd",
      branch: "branch",
      prUrl: "url",
    };
    const related = {
      trees: {
        items: [
          {
            id: "work",
            head: "other",
            branch: "branch",
            github: first.project,
          },
        ],
      },
      pulls: { items: [{ id: "pull", url: first.prUrl, head: first.head }] },
    };
    const wrapper = mount(OverviewSessions, {
      props: { ...props, data: { items: [first, create(1)] }, related },
    });
    expect(wrapper.text()).toContain("0 Token");
    expect(wrapper.text()).toContain("1 / 2");
    expect(wrapper.text()).toContain("用量未知");
    await wrapper.get(".summary").trigger("click");
    expect(wrapper.text()).toContain("部分计量");
    expect(wrapper.text()).not.toContain("查看工作树");
    expect(wrapper.emitted("task")).toBeUndefined();
    await wrapper.findAll(".actions button")[0].trigger("click");
    expect(wrapper.emitted("task")).toEqual([["request"]]);
    await wrapper.findAll(".actions button")[1].trigger("click");
    expect(wrapper.emitted("jump")).toEqual([["pulls", "pull"]]);
    wrapper.unmount();
  });
  it("expires transient activity in place without relaunching a session", async () => {
    vi.useFakeTimers();
    vi.setSystemTime(timestamp * 1000);
    try {
      const wrapper = mount(OverviewSessions, {
        props: {
          ...props,
          data: { items: [{ ...create(0), expiry: timestamp + 1 }] },
        },
      });
      expect(wrapper.text()).toContain("等待答复");
      await vi.advanceTimersByTimeAsync(2000);
      expect(wrapper.text()).toContain("状态过期");
      expect(wrapper.emitted("task")).toBeUndefined();
      wrapper.unmount();
    } finally {
      vi.useRealTimers();
    }
  });
});
