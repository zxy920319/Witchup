// @vitest-environment jsdom
import { mount } from "@vue/test-utils";
import { it, expect, vi } from "vitest";
import FileReview from "../src/FileReview.vue";
import { invoke } from "@tauri-apps/api/core";
vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
it("attributes 45 review fixtures and never declares unknowns safe", () => {
  const counts: Record<string, number> = {};
  for (const [folder, ext] of [
    ["Cache", "tmp"],
    ["Logs", "log"],
    ["CrashDumps", "dmp"],
    ["src", "part"],
    ["src", "crdownload"],
    ["src", "incomplete"],
    ["Documents", "tmp"],
    ["models", "gguf"],
    ["src", "unknown"],
  ]) {
    for (const days of [13, 14, 29, 30, 31]) {
      const path = folder + "\\" + days + "." + ext;
      const [advice, expected] = ["Documents", "models"].includes(folder)
        ? ["protect", "受保护"]
        : folder === "src" && ext !== "unknown" && days >= 14
          ? ["download", "14 天"]
          : folder !== "src" && days >= 30
            ? ["temporary", "30 天"]
            : ["keep", "来源未知"];
      counts[advice] = (counts[advice] ?? 0) + 1;
      const v = mount(FileReview, {
        props: {
          id: 5,
          file: { category: "other", entry: 1, duplicate: false, path, advice },
        },
      });
      expect(v.text()).toContain(expected);
      expect(v.text()).toContain("#5");
      expect(v.text()).toContain(path);
      expect(v.text()).not.toContain("安全");
      if (advice === "protect") expect(v.find("select").exists()).toBe(false);
      v.unmount();
    }
  }
  expect(counts).toEqual({ protect: 10, download: 12, temporary: 6, keep: 17 });
  expect(invoke).not.toHaveBeenCalled();
});
