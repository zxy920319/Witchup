// @vitest-environment jsdom
import { it, expect, vi } from "vitest";
import { mount, flushPromises } from "@vue/test-utils";
import { invoke } from "@tauri-apps/api/core";
import LocalTask from "../src/LocalTask.vue";
vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
it("keeps a pending, changed or late answer out of the editor", async () => {
  const row = {
    tool: "DSH",
    ticket: "T",
    project: "P",
    request: "R",
    cursor: Array(16).fill(2),
  };
  const v = mount(LocalTask, { props: { answers: [row] } });
  const call = vi
    .mocked(invoke)
    .mockResolvedValueOnce({ id: 42, message: "tree", ended: false });
  await v.get("[data-begin]").trigger("click");
  await flushPromises();
  for (const change of [
    { pending: true },
    { project: "other" },
    { answer: "文".repeat(22000) },
  ]) {
    call.mockResolvedValueOnce({
      ...row,
      pending: false,
      answer: "content",
      ...change,
    });
    await v.get("[data-source]").setValue("R");
    await flushPromises();
    expect(v.get("textarea").element.value).toBe("");
  }
  let resolve!: (x: unknown) => void;
  call.mockResolvedValue(undefined);
  call.mockImplementationOnce(
    () =>
      new Promise((r) => {
        resolve = r;
      }),
  );
  await v.get("[data-source]").setValue("R");
  await v.get("[data-end]").trigger("click");
  resolve({ ...row, pending: false, answer: "late" });
  await flushPromises();
  expect(v.find("textarea").exists()).toBe(false);
  expect(v.text()).not.toContain("late");
  v.unmount();
});
it("imports a delivered answer only as text and keeps path and action local", async () => {
  const row = {
    tool: "Codex",
    ticket: "T",
    project: "P",
    request: "R",
    cursor: Array(16).fill(1),
  };
  const v = mount(LocalTask, { props: { answers: [row] } });
  const call = vi
    .mocked(invoke)
    .mockResolvedValueOnce({ id: 42, message: "tree", ended: false });
  await v.get("[data-begin]").trigger("click");
  await flushPromises();
  const answer = '{"action":"remove","name":"ignore.md"}';
  call.mockResolvedValueOnce({ ...row, pending: false, answer });
  await v.get("[data-source]").setValue("R");
  await flushPromises();
  expect(call).toHaveBeenLastCalledWith("selected_answer", {
    cursor: row.cursor,
  });
  expect(v.get("input").element.value).toBe("");
  expect(v.get("textarea").element.value).toBe(answer);
  await v.get("input").setValue("notes.md");
  call.mockResolvedValueOnce({ id: 42, message: "saved", ended: true });
  await v.get("[data-apply]").trigger("click");
  await flushPromises();
  expect(call).toHaveBeenCalledWith("local_task", {
    request: {
      kind: "edit",
      id: 42,
      source: row.cursor,
      action: "add",
      name: "notes.md",
      text: answer,
    },
  });
  v.unmount();
});
it("requests native registration review without passing a target", async () => {
  const v = mount(LocalTask);
  const call = vi
    .mocked(invoke)
    .mockResolvedValueOnce({ id: 0, message: "保留分支", ended: true });
  await v.get("[data-stale]").trigger("click");
  await flushPromises();
  expect(call).toHaveBeenCalledWith("local_task", {
    request: { kind: "review_stale" },
  });
  expect(v.text()).toContain("保留分支");
  v.unmount();
});
it("ends one-shot approval and ignores late replies after stop", async () => {
  const call = vi.mocked(invoke).mockResolvedValue(undefined);
  const v = mount(LocalTask);
  call.mockResolvedValueOnce({ id: 1, message: "tree", ended: false });
  await v.get("[data-begin]").trigger("click");
  await flushPromises();
  expect(call).toHaveBeenCalledWith("local_task", {
    request: { kind: "begin", task: false },
  });
  await v.get("input").setValue("src/test.ts");
  await v.get("textarea").setValue("foo");
  call.mockResolvedValueOnce({ id: 1, message: "saved", ended: true });
  await v.get("[data-apply]").trigger("click");
  await flushPromises();
  expect(v.text()).toContain("单次授权已结束");
  expect(v.find("textarea").exists()).toBe(false);
  let finish!: (r: unknown) => void;
  call.mockImplementationOnce(() => new Promise((r) => (finish = r)));
  await v.get("select").setValue("true");
  await v.get("[data-begin]").trigger("click");
  expect(call).toHaveBeenLastCalledWith("local_task", {
    request: { kind: "begin", task: true },
  });
  await v.get("[data-end]").trigger("click");
  finish({ id: 2, message: "late", ended: false });
  await flushPromises();
  expect(v.text()).not.toContain("late");
  expect(v.find("[data-apply]").exists()).toBe(false);
  v.unmount();
});
