// @vitest-environment jsdom
import { it, expect, vi } from "vitest";
import { mount, flushPromises } from "@vue/test-utils";
import { invoke } from "@tauri-apps/api/core";
import Observer from "../src/Observer.vue";
vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
it("stops pending poll, clears results and ignores stale reply", async () => {
  vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
  const call = vi.mocked(invoke).mockResolvedValue(undefined);
  const v = mount(Observer);
  expect(call).not.toHaveBeenCalled();
  const reading = {
    project: "sample",
    scan: 1,
    at: 1,
    files: 4,
    bytes: 5,
    partial: true,
    change: null,
    ttl: 100,
  };
  let resolve!: (x: unknown) => void;
  call
    .mockResolvedValueOnce({
      choices: [
        { name: "same", token: "x" },
        { name: "same", token: "y" },
      ],
    })
    .mockResolvedValueOnce({ reading })
    .mockImplementationOnce(
      () =>
        new Promise((r) => {
          resolve = r;
        }),
    );
  await v.get("[data-list]").trigger("click");
  await flushPromises();
  await v.findAll("[data-project]")[1].trigger("click");
  await flushPromises();
  expect(v.text()).toContain("sample");
  await vi.advanceTimersByTimeAsync(5000);
  expect(call).toHaveBeenLastCalledWith("observe_local", {
    request: { action: "vault.summary", token: "y" },
  });
  await v.get("[data-stop]").trigger("click");
  resolve({ reading });
  await flushPromises();
  await vi.advanceTimersByTimeAsync(120000);
  expect(v.text()).not.toContain("sample");
  expect(call).toHaveBeenCalledTimes(4);
  v.unmount();
  vi.useRealTimers();
});
it("requests no Home data until opted in and clears it on a source switch", async () => {
  const call = vi.mocked(invoke).mockReset().mockResolvedValue(undefined);
  const v = mount(Observer);
  await v.get("button").trigger("click");
  expect(call).toHaveBeenLastCalledWith("stop_observing");
  await v.get("textarea").setValue("sample");
  call
    .mockResolvedValueOnce({ choices: [{ token: "unique", name: "test" }] })
    .mockResolvedValueOnce({
      home: {
        project: "demo",
        sensor: "sensor.test",
        count: 0,
        recent: false,
        latest: null,
      },
    });
  await v.get("[data-open]").trigger("click");
  await flushPromises();
  expect(call).toHaveBeenLastCalledWith("observe_local", {
    request: { action: "home.open", cpu: false, input: "sample" },
  });
  await v.get("[data-project]").trigger("click");
  await flushPromises();
  expect(v.text()).toContain("样本不足");
  expect(v.text()).toContain("sensor.test");
  await v.get("button").trigger("click");
  expect(v.text()).not.toContain("sensor.test");
  expect(call).toHaveBeenLastCalledWith("stop_observing");
  v.unmount();
});
it("switches between approved sensors and revokes one without extending the original deadline", async () => {
  vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "performance"] });
  const call = vi.mocked(invoke).mockReset().mockResolvedValue(undefined);
  const v = mount(Observer);
  try {
    await v.get("button").trigger("click");
    await v.get("textarea").setValue("fixture");
    const choices = [
      { name: "first", token: "one" },
      { name: "second", token: "two" },
    ];
    call
      .mockResolvedValueOnce({ choices })
      .mockResolvedValueOnce({
        choices,
        home: { sensor: "sensor.first", count: 0 },
      })
      .mockResolvedValueOnce({
        choices,
        device: "both",
        home: { sensor: "sensor.second", count: 0 },
      })
      .mockResolvedValueOnce({
        choices,
        device: "both",
        assessment: {
          decision: "无样本",
          evidence: "未取得记录",
          limits: "未知",
          next: "核对时间",
        },
        summaries: [
          { sensor: "sensor.first", count: 0 },
          { sensor: "sensor.second", count: 0 },
        ],
      })
      .mockResolvedValueOnce({ choices: [choices[1]] });
    await v.get("[data-open]").trigger("click");
    await flushPromises();
    await v.findAll("[data-project]")[0].trigger("click");
    await flushPromises();
    expect(v.text()).toContain("sensor.first");
    await v.findAll("[data-project]")[1].trigger("click");
    await flushPromises();
    expect(v.text()).toContain("sensor.second");
    await v.get("[data-device]").trigger("click");
    await flushPromises();
    expect(call).toHaveBeenLastCalledWith("observe_local", {
      request: { action: "home.device", token: "both" },
    });
    expect(v.get("[data-assessment]").text()).toContain("未取得记录");
    expect(v.get("[data-assessment]").text()).toContain("未调用模型");
    expect(v.findAll("article")).toHaveLength(2);
    await vi.advanceTimersByTimeAsync(80000);
    await v.findAll("[data-revoke]")[0].trigger("click");
    await flushPromises();
    expect(call).toHaveBeenLastCalledWith("observe_local", {
      request: { action: "home.revoke", token: "one" },
    });
    expect(v.find("[data-assessment]").exists()).toBe(false);
    expect(v.findAll("[data-project]")).toHaveLength(1);
    expect(v.text()).not.toContain("sensor.second");
    await vi.advanceTimersByTimeAsync(40000);
    expect(call).toHaveBeenLastCalledWith("stop_observing");
    expect(v.findAll("[data-project]")).toHaveLength(0);
  } finally {
    v.unmount();
    vi.useRealTimers();
  }
});
it("rejects a late local poll after switching to a newly granted device", async () => {
  vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
  const call = vi.mocked(invoke).mockReset();
  const v = mount(Observer);
  let resolve!: (x: unknown) => void;
  try {
    call
      .mockResolvedValueOnce({ choices: [{ token: "old", name: "vault" }] })
      .mockImplementationOnce(
        () =>
          new Promise((r) => {
            resolve = r;
          }),
      )
      .mockResolvedValueOnce(undefined)
      .mockResolvedValueOnce({ choices: [{ token: "new", name: "device" }] })
      .mockResolvedValueOnce({
        choices: [],
        home: { sensor: "sensor.fresh", count: 0 },
      });
    await v.get("[data-list]").trigger("click");
    await flushPromises();
    await v.get("[data-project]").trigger("click");
    await v.get("button").trigger("click");
    await v.get("textarea").setValue("fixture");
    await v.get("[data-open]").trigger("click");
    await flushPromises();
    await v.get("[data-project]").trigger("click");
    await flushPromises();
    resolve({
      reading: { project: "late-project", ttl: 100, bytes: 5, files: 1 },
    });
    await flushPromises();
    await vi.advanceTimersByTimeAsync(10000);
    expect(v.text()).toContain("sensor.fresh");
    expect(v.text()).not.toContain("late-project");
    expect(call).toHaveBeenCalledTimes(5);
    call.mockResolvedValueOnce(undefined);
  } finally {
    v.unmount();
    vi.useRealTimers();
  }
});
it("clears CPU opt-in and object choices when starting a new report", async () => {
  const call = vi.mocked(invoke).mockReset().mockResolvedValue(undefined);
  const v = mount(Observer);
  expect(call).not.toHaveBeenCalled();
  await v.get("button").trigger("click");
  expect(v.get("[data-open]").attributes("disabled")).toBeDefined();
  await v.get('input[type="checkbox"]').setValue(true);
  await v.get("textarea").setValue("first");
  call.mockResolvedValueOnce({ choices: [{ token: "one", name: "former" }] });
  await v.get("[data-open]").trigger("click");
  await flushPromises();
  expect(call).toHaveBeenLastCalledWith("observe_local", {
    request: { action: "home.open", cpu: true, input: "first" },
  });
  await v.get("[data-stop]").trigger("click");
  expect(v.text()).not.toContain("former");
  expect(
    (v.get('input[type="checkbox"]').element as HTMLInputElement).checked,
  ).toBe(false);
  await v.get("textarea").setValue("invalid");
  call.mockRejectedValueOnce("invalid");
  await v.get("[data-open]").trigger("click");
  await flushPromises();
  expect(call).toHaveBeenLastCalledWith("stop_observing");
  expect(v.text()).toContain("请核对样本格式和授权");
  expect(v.get("textarea").element.value).toBe("");
  expect(v.find("[data-project]").exists()).toBe(false);
  v.unmount();
});
it("binds a pasted Vault summary to the chosen scan only", async () => {
  vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
  const v = mount(Observer);
  const reading = {
    project: "alpha",
    scan: 1,
    files: 12,
    bytes: 120,
    partial: false,
    ttl: 100,
    at: 1,
  };
  const report = {
    source: "Vault",
    project: "alpha",
    files: 12,
    bytes: 120,
    partial: false,
    repository: "org/repo",
    worktrees: 1,
    captured: 100,
    tools: { git: "available", python: "unknown", node: "missing" },
  };
  const call = vi
    .mocked(invoke)
    .mockResolvedValue(undefined)
    .mockResolvedValueOnce({ choices: [{ name: "alpha", token: "x" }] })
    .mockResolvedValueOnce({ reading: { ...reading, report } })
    .mockResolvedValueOnce({ reading: { ...reading, scan: 2 } });
  await v.get("[data-list]").trigger("click");
  await flushPromises();
  await v.get("textarea").setValue(JSON.stringify(report));
  await v.get("[data-project]").trigger("click");
  await flushPromises();
  expect(call).toHaveBeenLastCalledWith("observe_local", {
    request: {
      action: "vault.project",
      token: "x",
      report: JSON.stringify(report),
    },
  });
  expect(v.text()).toContain("org/repo");
  expect(v.text()).toContain("Python 未知");
  await vi.advanceTimersByTimeAsync(5000);
  expect(v.text()).not.toContain("org/repo");
  expect(v.text()).toContain("第 2 次");
  v.unmount();
  vi.useRealTimers();
});
