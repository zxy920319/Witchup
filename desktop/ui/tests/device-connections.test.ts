// @vitest-environment jsdom
import { mount, flushPromises } from "@vue/test-utils";
import { afterEach, expect, it, vi } from "vitest";
import DeviceConnections from "../src/DeviceConnections.vue";
import { selection } from "../src/hubProjects";
const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke }));
HTMLDialogElement.prototype.close = function () {
  this.open = false;
};
const project = {
  workspace_id: "one",
  device_id: "device",
  project_id: "spring",
  origin: "https://demo.invalid",
  name: "春季计划",
  business_access: true,
  access_pending: false,
  use_device_flag: true,
};
const view = {
  revision: 1,
  projects: [project],
  selected: project,
  folder: { path: "D:/Studio", binding: project },
};
function report(
  access = "workspace",
  connection = "online",
  action = "available",
  expires_at: number | null = null,
) {
  return {
    connection,
    last_verified: {
      access,
      action,
      checked_at: 1700000000,
      expires_at,
      access_pending: action === "occupied",
    },
  };
}
function open(
  read: () => unknown,
  check: string | undefined = "verified",
  catalog = view,
) {
  invoke.mockImplementation(async (op) => {
    if (op === "hub_projects") return structuredClone(catalog);
    if (op === "workspace_access") return read();
    if (op === "assistant_connection")
      return { model: "fixture", projects: 1, development: "studio" };
    if (op === "open_workspace_access") return;
    throw Error(op);
  });
  return mount(DeviceConnections, {
    props: { computer: "书房电脑", check },
    attachTo: document.body,
  });
}
afterEach(() => {
  invoke.mockReset();
  vi.useRealTimers();
});
it("reads local settings when the status arrives after mount, and only sends the Hub origin to manage", async () => {
  const v = open(() => report("workspace", "online", "occupied"), "");
  await v.setProps({ check: "verified" });
  await flushPromises();
  expect(v.get(".workspace-lead").text()).toContain("书房电脑上的 Codex已授权");
  expect(v.text()).toContain("任务正由其他会话处理");
  expect(v.text()).toContain("项目待同步");
  expect(v.text()).toContain("已允许手机开发派发");
  await v.get(".workspace-lead button").trigger("click");
  expect(invoke).toHaveBeenCalledWith("open_workspace_access", {
    origin: project.origin,
  });
  expect(invoke.mock.calls.map((c) => c[0])).not.toContain(
    "mobile_development",
  );
  v.unmount();
});
it("never keeps an online grant after disconnect, then reflects revocation without clearing the folder or local permissions", async () => {
  let current = report();
  const v = open(() => current);
  await flushPromises();
  await v.setProps({ offline: true });
  expect(v.get(".access-state").text()).toBe("待核实");
  expect(v.text()).toContain("上次核对为「已授权」");
  current = report("revoked");
  await v.setProps({ offline: false });
  await flushPromises();
  expect(v.get(".access-state").text()).toBe("已撤销");
  expect(v.get(".project-picker input").attributes("disabled")).toBeDefined();
  expect(v.get(".project-actions").text()).not.toContain("同步项目");
  expect(v.text()).toContain("D:/Studio");
  expect(v.text()).toContain("已允许手机开发派发");
  expect(v.text()).not.toContain("进程已停");
  expect(
    invoke.mock.calls
      .filter(([op]) => op === "hub_projects")
      .every(([, args]) => args.request.kind === "list"),
  ).toBe(true);
  v.unmount();
});
it.each([
  ["credential_inactive", "凭据已失效"],
  ["client_unavailable", "无法核验本机 Client"],
  ["offline", "上次核对"],
])("treats %s as unverified, not revoked", async (connection, hint) => {
  const v = open(() => report("workspace", connection));
  await flushPromises();
  expect(v.get(".access-state").text()).toBe("待核实");
  expect(v.text()).toContain(hint);
  v.unmount();
});
it("ignores an earlier project's response and expires the current legacy scope", async () => {
  vi.useFakeTimers({ toFake: ["Date", "setTimeout", "clearTimeout"] });
  let resolve!: (data: unknown) => void;
  const first = new Promise((r) => (resolve = r));
  const v = open(
    vi
      .fn()
      .mockReturnValueOnce(first)
      .mockReturnValue(
        report("legacy", "online", "available", Date.now() / 1000 + 2),
      ),
  );
  await flushPromises();
  v.getComponent({ name: "HubProjectPicker" }).vm.$emit(
    "selected",
    selection({ ...view, selected: { ...project, project_id: "other" } }),
  );
  resolve(report());
  await flushPromises();
  expect(v.get(".access-state").text()).toBe("旧版授权");
  expect(v.get(".directory").text()).not.toContain("D:/Studio");
  await vi.advanceTimersByTimeAsync(2100);
  expect(v.get(".access-state").text()).toBe("已过期");
  v.unmount();
});
it("removes a stale sync action on revocation, then rechecks when connectivity returns", async () => {
  const selected = { ...project, access_pending: true };
  let current = report("workspace", "online", "occupied");
  const v = open(() => current, "verified", {
    ...view,
    projects: [selected],
    selected,
  });
  await flushPromises();
  expect(v.get(".project-actions").text()).toContain("同步项目");
  current = report("revoked");
  window.dispatchEvent(new Event("online"));
  await flushPromises();
  expect(v.get(".access-state").text()).toBe("已撤销");
  expect(v.get(".project-actions").text()).not.toContain("同步项目");
  expect(
    invoke.mock.calls
      .filter(([op]) => op === "hub_projects")
      .every(([, args]) => args.request.kind === "list"),
  ).toBe(true);
  v.unmount();
});
