// @vitest-environment jsdom
import { expect, it, vi } from "vitest";
import { mount, flushPromises } from "@vue/test-utils";
import { invoke } from "@tauri-apps/api/core";
import Proposal from "../src/Proposal.vue";
vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
const card = {
  phase: "review" as const,
  project: "p",
  ticket: "t",
  request: "r",
  revision: 9,
};
it("sends only the selected request, never starts without approval", async () => {
  const view = mount(Proposal, { props: { card, paused: true } });
  expect(view.get("[data-approve]").attributes("disabled")).toBeDefined();
  expect(invoke).not.toHaveBeenCalled();
  await view.setProps({ paused: false });
  await view.get("[data-approve]").trigger("click");
  await flushPromises();
  expect(invoke).toHaveBeenLastCalledWith("approve_proposal", { request: "r" });
  await view.setProps({ card: { ...card, phase: "running" } });
  expect(view.find("[data-approve]").exists()).toBe(false);
  await view.get("[data-stop]").trigger("click");
  await flushPromises();
  expect(invoke).toHaveBeenLastCalledWith("stop_proposal", { request: "r" });
  await view.setProps({ card: { ...card, phase: "stopping" } });
  expect(view.text()).toContain("等待确认");
  expect(view.find("button").exists()).toBe(false);
});
it("reconciles an offline stop without a fresh approval", async () => {
  const view = mount(Proposal, {
    props: { card: { ...card, phase: "stopped_pending" }, paused: false },
  });
  expect(view.find("[data-approve]").exists()).toBe(false);
  expect(view.text()).toContain("待同步");
  await view.get("[data-sync]").trigger("click");
  await flushPromises();
  expect(invoke).toHaveBeenLastCalledWith("sync_stop", { request: "r" });
});
it("blocks approval on stale state but retains the request-bound stop", async () => {
  vi.mocked(invoke).mockClear();
  const view = mount(Proposal, { props: { card, paused: false, stale: true } });
  expect(view.get("[data-approve]").attributes("disabled")).toBeDefined();
  await view.get("[data-approve]").trigger("click");
  expect(invoke).not.toHaveBeenCalled();
  await view.get("[data-stop]").trigger("click");
  expect(invoke).toHaveBeenCalledWith("stop_proposal", { request: "r" });
  view.unmount();
});
it("never labels an unconfirmed exit successful", () => {
  const view = mount(Proposal, {
    props: { card: { ...card, phase: "unknown" }, paused: false },
  });
  expect(view.text()).toContain("勿重复派发");
  expect(view.find("button").exists()).toBe(false);
});
