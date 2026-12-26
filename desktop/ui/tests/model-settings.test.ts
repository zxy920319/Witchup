// @vitest-environment jsdom
import { mount, flushPromises } from "@vue/test-utils";
import { it, expect, vi, beforeEach } from "vitest";

import ModelSettings from "../src/ModelSettings.vue";
const call = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({
  invoke: (op: string, args: unknown) => op === "model_settings_impact" ? Promise.resolve(false) : call(op, args),
}));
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
it("shows a command-line preference as managed and hands off to the tools dialog", async () => {
  call.mockResolvedValueOnce({
    revision: 3,
    preference: {
      protocol: "grok",
      endpoint: "grok://local",
      model: "Grok (xAI)",
      timeout_seconds: 90,
      credential: "anonymous",
    },
  });
  const v = mount(ModelSettings);
  try {
    await v.get("[data-model-settings]").trigger("click");
    await flushPromises();
    expect(v.text()).toContain("由本机命令行工具管理");
    expect(v.text()).toContain("Grok (xAI)");
    expect(v.find("[data-model]").exists()).toBe(false);
    expect(v.find("[data-save-profile]").exists()).toBe(false);
    expect(v.find("[data-clear-profile]").exists()).toBe(true);
    await v.get("[data-manage-tools]").trigger("click");
    expect(v.emitted("manage-tools")).toHaveLength(1);
    expect(call).toHaveBeenCalledTimes(1);
  } finally {
    v.unmount();
  }
});
it("fills a local preset, lists discovered models and saves the one the user picks", async () => {
  call
    .mockResolvedValueOnce(empty)
    .mockResolvedValueOnce(["qwen3:8b", "llama3.1:8b"])
    .mockResolvedValueOnce({ revision: 1, preference: null });
  const v = mount(ModelSettings);
  try {
    await v.get("[data-model-settings]").trigger("click");
    await flushPromises();
    await v.get('[data-preset="11434"]').trigger("click");
    await flushPromises();
    expect(call).toHaveBeenCalledWith("local_models", { port: 11434 });
    expect((v.get("[data-endpoint]").element as HTMLInputElement).value).toBe(
      "http://127.0.0.1:11434",
    );
    expect((v.get("[data-protocol]").element as HTMLSelectElement).value).toBe(
      "ollama",
    );
    expect((v.get("[data-model]").element as HTMLInputElement).value).toBe("");
    expect(v.text()).toContain("已发现 2 个模型");
    await v.get("[data-model-pick]").setValue("llama3.1:8b");
    expect((v.get("[data-model]").element as HTMLInputElement).value).toBe(
      "llama3.1:8b",
    );
    await v.get("[data-save-profile]").trigger("click");
    await flushPromises();
    expect(call).toHaveBeenLastCalledWith("model_settings_update", {
      purpose: "default",
      expected: 0,
      edit: {
        action: "save",
        preference: {
          protocol: "ollama",
          endpoint: "http://127.0.0.1:11434",
          model: "llama3.1:8b",
          timeout_seconds: 30,
          credential: "anonymous",
        },
      },
    });
  } finally {
    v.unmount();
  }
});
it("marks the first invalid field after an attempted save and moves focus to it", async () => {
  call.mockResolvedValueOnce({ revision: 1, preference: profile });
  const v = mount(ModelSettings, { attachTo: document.body });
  try {
    await v.get("[data-model-settings]").trigger("click");
    await flushPromises();
    await v.get("[data-endpoint]").setValue("https://model.invalid/sk-test");
    await v.get("[data-save-profile]").trigger("click");
    await flushPromises();
    expect(call).toHaveBeenCalledTimes(1);
    expect(v.get("[data-endpoint]").attributes("aria-invalid")).toBe("true");
    expect(v.get("[data-model]").attributes("aria-invalid")).toBe("false");
    expect(document.activeElement).toBe(
      v.get("[data-endpoint]").element,
    );
    expect(v.text()).toContain("请检查模型、地址和超时");
    await v.get("[data-endpoint]").setValue(profile.endpoint);
    expect(v.get("[data-endpoint]").attributes("aria-invalid")).toBe("false");
    expect(v.find(".model-error").exists()).toBe(false);
  } finally {
    v.unmount();
    document.body.innerHTML = "";
  }
});
it("keeps the purpose visible while loading and makes it available after a read failure", async () => {
  let rejectRead!: (reason?: unknown) => void;
  call.mockImplementationOnce(
    () =>
      new Promise((_, reject) => {
        rejectRead = reject;
      }),
  );
  const v = mount(ModelSettings);
  try {
    await v.get("[data-model-settings]").trigger("click");
    await v.vm.$nextTick();
    expect(v.get("[data-purpose]").exists()).toBe(true);
    expect(
      (v.get("[data-purpose]").element as HTMLSelectElement).disabled,
    ).toBe(true);
    expect(v.text()).toContain("正在核对配置");
    rejectRead(new Error("host error"));
    await flushPromises();
    expect(v.text()).toContain("配置读取失败，请重试。");
    expect(v.text()).toContain("读取失败，请重试");
    expect(
      (v.get("[data-purpose]").element as HTMLSelectElement).disabled,
    ).toBe(false);
    expect(v.find("[data-save-profile]").exists()).toBe(false);
    expect(call).toHaveBeenCalledTimes(1);
  } finally {
    v.unmount();
  }
});
it("opens the advanced section and marks its summary when a time-out blocks save", async () => {
  call.mockResolvedValueOnce({
    revision: 1,
    preference: { ...profile, credential: "anonymous" },
  });
  const v = mount(ModelSettings, {
    props: { initialPurpose: "default" },
    attachTo: document.body,
  });
  try {
    await flushPromises();
    const details = v.get("details.model-advanced");
    expect((details.element as HTMLDetailsElement).open).toBe(false);
    await v.get("[data-timeout]").setValue("0");
    await v.get("[data-save-profile]").trigger("click");
    await flushPromises();
    expect(call).toHaveBeenCalledTimes(1);
    expect((v.get("details.model-advanced").element as HTMLDetailsElement).open).toBe(true);
    expect(v.get("[data-timeout]").attributes("aria-invalid")).toBe("true");
    expect(document.activeElement).toBe(v.get("[data-timeout]").element);
    expect(v.get("summary").text()).toContain("请检查超时");
  } finally {
    v.unmount();
    document.body.innerHTML = "";
  }
});
