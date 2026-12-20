// @vitest-environment jsdom
import { it, expect, vi } from "vitest";
import { mount, flushPromises } from "@vue/test-utils";
import { invoke } from "@tauri-apps/api/core";
import Review from "../src/TicketReview.vue";
vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
it("clears late answers and does not send review history", async () => {
  const call = vi.mocked(invoke);
  let finish!: (v: unknown) => void;
  call.mockReturnValueOnce(new Promise((r) => (finish = r)));
  const v = mount(Review);
  await v.get("textarea").setValue("fixture");
  await v.get("[data-review]").trigger("click");
  await v.findAll("button")[2].trigger("click");
  finish([{ review: "late" }]);
  await flushPromises();
  expect(v.text()).not.toContain("late");
  expect(call.mock.calls.map((c) => c[0])).toEqual([
    "ticket_review",
    "close_explanation",
  ]);
  v.unmount();
});
