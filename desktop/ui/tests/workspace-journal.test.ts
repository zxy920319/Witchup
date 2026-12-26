// @vitest-environment jsdom
import { mount, flushPromises } from "@vue/test-utils";
import { it, expect, vi, beforeEach, afterEach } from "vitest";
import { invoke } from "@tauri-apps/api/core";
import WorkspaceOverview from "../src/WorkspaceOverview.vue";
import {
  journal,
  since,
  maskFor,
  type Snapshot,
} from "../src/workspaceJournal";
vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
const call = vi.mocked(invoke);
const now = new Date(2026, 1, 1, 1, 0, 0);
const time = now.getTime() / 1000;
const snapshot = (n = 1): Snapshot => ({
  scope: "test",
  fetchedAt: time,
  items: [{ id: "one", project: "example/app", branch: "release" }],
  partial: false,
  events: Array.from({ length: n }, (_, i) => ({
    id: String(i),
    token: String(i).padStart(64, "0"),
    ref: "one",
    project: "example/app",
    time: time - i * 60,
    actor: "未知",
    title: "work " + i,
    seen: 0,
  })),
});
beforeEach(() => {
  call.mockReset();
  vi.spyOn(document, "hasFocus").mockReturnValue(true);
});
afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  vi.useRealTimers();
});
it("uses calendar days, filters independently and retains concurrent events unless full commit identity matches", () => {
  const trees = snapshot(3);
  trees.events[1].time = time;
  trees.events[0].seen = maskFor("", "");
  trees.events[2].time = since("day", now) - 1;
  const sessions = snapshot();
  sessions.events[0].device = "work";
  expect(journal({ trees }, "", "", "new", now)).toHaveLength(2);
  expect(journal({ trees }, "example/app", "", "new", now)).toHaveLength(3);
  expect(journal({ trees, sessions }, "", "work", "day", now)).toHaveLength(1);
  expect(journal({ trees, sessions }, "", "", "day", now)).toHaveLength(3);
  sessions.events[0].commit = trees.events[0].commit = "b".repeat(40);
  const merged = journal({ trees, sessions }, "", "", "week", now);
  expect(merged).toHaveLength(3);
  expect(merged.find((e) => e.commit)?.origins).toEqual(["sessions", "trees"]);
  expect(since("month", now)).toBe(new Date(2026, 0, 3).getTime() / 1000);
});
it("requires explicit remote reads and rejects late responses after hiding", async () => {
  let finish!: (s: Snapshot) => void;
  call.mockImplementation(async (_, args: any) => {
    if (args.source === "trees") return snapshot();
    if (args.source === "pulls")
      return new Promise<Snapshot>((r) => (finish = r));
    throw "授权不可用";
  });
  const v = mount(WorkspaceOverview, { props: { active: true } });
  await flushPromises();
  expect(v.text()).toContain("授权不可用");
  expect(v.text()).toContain("work 0");
  expect(call).toHaveBeenCalledTimes(2);
  await v
    .findAll("button")
    .find((b) => b.text().includes("读取 GitHub"))!
    .trigger("click");
  expect(call).toHaveBeenCalledWith("workspace_read", { source: "pulls" });
  await v.setProps({ active: false });
  const secret = snapshot();
  secret.events[0].title = "old account";
  finish(secret);
  await flushPromises();
  expect(v.text()).not.toContain("old account");
  expect(v.text()).not.toContain("work 0");
  v.unmount();
});
it("marks only rendered foreground rows and never marks a failed or background page", async () => {
  vi.useFakeTimers();
  let observe!: (entries: any[]) => void;
  vi.stubGlobal(
    "IntersectionObserver",
    class {
      constructor(cb: any) {
        observe = cb;
      }
      observe() {}
      disconnect() {}
    },
  );
  call.mockImplementation(async (_, args: any) =>
    args?.source === "trees" ? snapshot(20) : null,
  );
  const v = mount(WorkspaceOverview, { props: { active: true } });
  await flushPromises();
  expect(v.findAll("[data-entry]")).toHaveLength(8);
  const entry = v.get('[data-entry="1"]');
  const show = () => observe([{ target: entry.element, intersectionRatio: 1 }]);
  show();
  vi.mocked(document.hasFocus).mockReturnValue(false);
  await vi.advanceTimersByTimeAsync(500);
  expect(call).toHaveBeenCalledTimes(2);
  vi.mocked(document.hasFocus).mockReturnValue(true);
  show();
  await vi.advanceTimersByTimeAsync(500);
  expect(call).toHaveBeenCalledWith("workspace_viewed", {
    mask: 1,
    tokens: ["1".padStart(64, "0")],
  });
  expect(call).toHaveBeenCalledTimes(3);
  v.unmount();
});
