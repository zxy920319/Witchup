// @vitest-environment jsdom
import { mount, flushPromises } from "@vue/test-utils";
import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";
import { invoke } from "@tauri-apps/api/core";
import { createPinia, setActivePinia } from "pinia";
import DecisionPanel from "../src/DecisionPanel.vue";
import WorkspaceOverview from "../src/WorkspaceOverview.vue";
import DeskPanel from "../src/DeskPanel.vue";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
const call = vi.mocked(invoke);
const until = Math.floor(Date.now() / 1000) + 180;
const session = {
  source: "sessions" as const,
  expiry: until,
  reason: "委托等待答复",
  rank: 0,
  token: "one",
  seen: false,
  later: 0,
  targets: [{ project: "one", label: "coding task", id: "one" }],
};
const pr = {
  ...session,
  source: "pulls" as const,
  reason: "请你评审",
  rank: 2,
  token: "two",
  targets: [{ project: "two", label: "Review", id: "two" }],
};
const data = (source: string) => ({
  items: [],
  events: [],
  scope: "test",
  partial: false,
  fetchedAt: until - 180,
  decisions: source === "sessions" ? [session] : source === "pulls" ? [pr] : [],
});
beforeEach(() => {
  call.mockReset();
  setActivePinia(createPinia());
});
afterEach(() => vi.useRealTimers());
describe("Workspace decisions", () => {
  it("uses the same counts and opt-in sources for Alt+Home and Overview", async () => {
    call.mockImplementation(async (op, args: any) =>
      op === "decision_read" || op === "workspace_read"
        ? data(args.source)
        : [],
    );
    const a = mount(WorkspaceOverview, { props: { active: true } });
    const b = mount(DeskPanel, {
      global: { stubs: { BindingStatus: true, VolumeSnapshot: true } },
    });
    const dialog = b.get("dialog").element as HTMLDialogElement;
    dialog.showModal = () => (dialog.open = true);
    (b.vm as any).open("inbox");
    await flushPromises();
    expect(
      call.mock.calls.filter(
        ([, a]: any) => a?.source === "pulls" || a?.source === "hub",
      ),
    ).toHaveLength(0);
    for (const v of [a, b]) {
      expect(v.get("[data-decision-count]").text()).toBe("1");
      await v
        .findAll("button")
        .find((b) => b.text() === "核对 GitHub")!
        .trigger("click");
      await flushPromises();
      expect(v.get("[data-decision-count]").text()).toBe("2");
    }
    const detail = { token: "one", flags: { seen: true, later: until } };
    window.dispatchEvent(new CustomEvent("wumode-decision", { detail }));
    await flushPromises();
    for (const v of [a, b]) {
      expect(v.get("[data-decision-count]").text()).toBe("1");
      expect(v.text()).toContain("请你评审");
      v.unmount();
    }
  });
  it("keeps one group, separates defer from reading and never executes it on refresh", async () => {
    const targets = ["foo", "bar", "baz"].map((id) => ({
      project: id,
      id,
      label: id,
    }));
    const row = { ...session, targets, reason: "额度" };
    const v = mount(DecisionPanel, {
      props: { data: { sessions: { decisions: [row] } } },
    });
    expect(v.get("[data-decision-count]").text()).toBe("1");
    await v
      .findAll("button")
      .find((b) => b.text().includes("影响 3 项"))!
      .trigger("click");
    expect(v.findAll(".decision-link")).toHaveLength(3);
    call.mockResolvedValueOnce({ seen: true, later: 0 });
    await v
      .findAll("button")
      .find((b) => b.text() === "标为已读")!
      .trigger("click");
    await flushPromises();
    expect(v.get("[data-decision-count]").text()).toBe("1");
    call.mockResolvedValueOnce({ seen: true, later: until });
    await v
      .findAll("button")
      .find((b) => b.text() === "暂缓 1 小时")!
      .trigger("click");
    await flushPromises();
    expect(v.get("[data-decision-count]").text()).toBe("0");
    await v.get('[aria-label="刷新待处理"]').trigger("click");
    expect(v.emitted("refresh")).toEqual([["sessions"], ["trees"]]);
    expect(call.mock.calls.map((c) => c[0])).toEqual([
      "decision_mark",
      "decision_mark",
    ]);
    await v.setProps({
      data: { sessions: { decisions: [{ ...row, token: "fresh" }] } },
    });
    expect(v.get("[data-decision-count]").text()).toBe("1");
    v.unmount();
  });
  it("drops revoked and expired rows, keeps independent sources on refusal and rechecks vanished targets", async () => {
    const v = mount(DecisionPanel, {
      props: {
        data: {
          sessions: { decisions: [session] },
          pulls: { decisions: [pr] },
        },
      },
    });
    call.mockRejectedValueOnce("denied");
    await v.get(".decision-link").trigger("click");
    await flushPromises();
    expect(v.emitted("refresh")).toEqual([["sessions"]]);
    expect(v.text()).toContain("未能定位");
    await v.setProps({
      data: { pulls: { decisions: [pr] } },
      failures: { sessions: "权限不足" },
    });
    expect(v.text()).not.toContain("coding task");
    expect(v.text()).toContain("请你评审");
    expect(v.text()).toContain("部分不可用");
    await v.setProps({
      data: { pulls: { decisions: [{ ...pr, expiry: 1 }] } },
    });
    expect(v.get("[data-decision-count]").text()).toBe("0");
    expect(v.text()).toContain("证据过期");
    v.unmount();
  });
});
