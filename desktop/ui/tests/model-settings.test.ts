// @vitest-environment jsdom
import { mount, flushPromises } from "@vue/test-utils";
import { it, expect, vi, beforeEach } from "vitest";
import { invoke } from "@tauri-apps/api/core";
import ModelSettings from "../src/ModelSettings.vue";
vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
const call = vi.mocked(invoke);
const profile = {
  protocol: "open_ai_compatible",
  model: "model-1",
  endpoint: "https://model.invalid/v1",
  credential: "protected_slot",
  timeout_seconds: 40,
};
const empty = { revision: 0, preference: null };
beforeEach(() => {
  call.mockReset();
});
it("reads on demand and saves only typed preferences for the selected purpose", async () => {
  call
    .mockResolvedValueOnce(empty)
    .mockResolvedValueOnce({ revision: 1, preference: profile })
    .mockResolvedValueOnce(empty);
  const v = mount(ModelSettings);
  expect(call).not.toHaveBeenCalled();
  await v.get("[data-model-settings]").trigger("click");
  await flushPromises();
  expect(call).toHaveBeenCalledWith("model_settings_read", {
    purpose: "default",
  });
  for (const [name, value] of Object.entries({
    protocol: profile.protocol,
    model: profile.model,
    endpoint: profile.endpoint,
    credential: profile.credential,
    timeout: 40,
  })) {
    await v.get("[data-" + name + "]").setValue(value);
  }
  await v.get("[data-save-profile]").trigger("click");
  await flushPromises();
  expect(call).toHaveBeenLastCalledWith("model_settings_update", {
    purpose: "default",
    expected: 0,
    edit: { action: "save", preference: profile },
  });
  expect(v.text()).toContain("尚未验证连接");
  await v.get("[data-purpose]").setValue("ticket_review");
  await flushPromises();
  expect(call).toHaveBeenLastCalledWith("model_settings_read", {
    purpose: "ticket_review",
  });
  expect((v.get("[data-endpoint]").element as HTMLInputElement).value).toBe("");
  expect(v.find("[data-clear-profile]").exists()).toBe(false);
  expect(call).toHaveBeenCalledTimes(3);
  v.unmount();
});
it("rejects inline secrets before IPC and never echoes host errors or retries a write", async () => {
  call
    .mockResolvedValueOnce({ revision: 4, preference: profile })
    .mockRejectedValueOnce("sensitive diagnostic");
  const v = mount(ModelSettings);
  await v.get("[data-model-settings]").trigger("click");
  await flushPromises();
  await v.get("[data-endpoint]").setValue("https://a:b@model.invalid");
  await v.get("[data-save-profile]").trigger("click");
  expect(call).toHaveBeenCalledTimes(1);
  await v.get("[data-clear-profile]").trigger("click");
  await flushPromises();
  expect(call).toHaveBeenLastCalledWith("model_settings_update", {
    purpose: "default",
    expected: 4,
    edit: { action: "clear" },
  });
  expect(v.text()).toContain("未确认更改");
  expect(v.text()).not.toContain("sensitive diagnostic");
  expect(v.text()).not.toContain("已保存 · 版本");
  expect(v.find("[data-save-profile]").exists()).toBe(false);
  expect(v.find("[data-clear-profile]").exists()).toBe(false);
  expect(call).toHaveBeenCalledTimes(2);
  v.unmount();
});
it("keeps disallowed endpoint paths and embedded key-like values out of IPC", async () => {
  call.mockResolvedValueOnce({ revision: 2, preference: profile });
  const v = mount(ModelSettings);
  try {
    await v.get("[data-model-settings]").trigger("click");
    await flushPromises();
    for (const endpoint of [
      "https://model.invalid/sk-test",
      "https://model.invalid/v1/../api",
      "http://model.invalid/api",
      "https://model.invalid:0",
      "http://127.1:8000",
      "https://model.invalid/api?token=sample",
    ]) {
      await v.get("[data-endpoint]").setValue(endpoint);
      await v.get("[data-save-profile]").trigger("click");
      expect(call).toHaveBeenCalledTimes(1);
    }
    await v.get("[data-endpoint]").setValue(profile.endpoint);
    await v.get("[data-model]").setValue("org/sk-test");
    await v.get("[data-save-profile]").trigger("click");
    expect(call).toHaveBeenCalledTimes(1);
  } finally {
    v.unmount();
  }
});
it("clears a rejected stored profile only at its observed revision", async () => {
  call
    .mockResolvedValueOnce({ invalid: true, preference: null, revision: 7 })
    .mockResolvedValueOnce({ ...empty, revision: 8 });
  const v = mount(ModelSettings);
  await v.get("[data-model-settings]").trigger("click");
  await flushPromises();
  expect(v.text()).toContain("原配置未通过检查");
  expect((v.get("[data-endpoint]").element as HTMLInputElement).value).toBe("");
  await v.get("[data-clear-profile]").trigger("click");
  await flushPromises();
  expect(call).toHaveBeenLastCalledWith("model_settings_update", {
    purpose: "default",
    expected: 7,
    edit: { action: "clear" },
  });
  expect(v.find("[data-clear-profile]").exists()).toBe(false);
  v.unmount();
});
it("requires a fresh read after a lost write reply and ignores a late result", async () => {
  vi.useFakeTimers();
  let finish!: (value: unknown) => void;
  call
    .mockResolvedValueOnce({ revision: 1, preference: profile })
    .mockImplementationOnce(() => new Promise((resolve) => (finish = resolve)))
    .mockResolvedValueOnce({ revision: 3, preference: null });
  const v = mount(ModelSettings);
  try {
    await v.get("[data-model-settings]").trigger("click");
    await vi.advanceTimersByTimeAsync(1);
    await v.get("[data-save-profile]").trigger("click");
    await vi.advanceTimersByTimeAsync(6100);
    expect(v.text()).toContain("未确认更改");
    expect(v.find("[data-clear-profile]").exists()).toBe(false);
    await v.get("[data-read-profile]").trigger("click");
    await vi.advanceTimersByTimeAsync(1);
    finish({ revision: 2, preference: profile });
    await vi.advanceTimersByTimeAsync(1);
    expect((v.get("[data-model]").element as HTMLInputElement).value).toBe("");
    expect(call).toHaveBeenCalledTimes(3);
  } finally {
    v.unmount();
    vi.useRealTimers();
  }
});
