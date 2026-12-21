import type { useInventory } from "./inventory";

// Both views describe only this process's most recent task cards.
export function taskSnapshot(
  inventory: ReturnType<typeof useInventory>,
  now: number,
) {
  const age = now - inventory.lastSnapshotAt;
  if (
    !Number.isFinite(age) ||
    age < 0 ||
    age > 4000 ||
    inventory.stale ||
    inventory.state.failure
  )
    return null;
  const s = inventory.state;
  const cards = [s.proposal, ...(s.batch ?? []).map((b) => b.card)];
  const byRequest = new Map<string, string>();
  for (const card of cards) {
    if (!card) continue;
    if (
      ![
        "checking",
        "waiting",
        "review",
        "starting",
        "running",
        "stopping",
        "reconciling",
        "declined",
        "withdrawn",
        "stopped_pending",
        "stopped",
        "proposed",
        "change_review",
        "applying",
        "applied",
        "unknown",
      ].includes(card.phase)
    )
      return null;
    const old = byRequest.get(card.request);
    if (!card.request || (old && old !== card.phase)) return null;
    byRequest.set(card.request, card.phase);
  }
  return byRequest;
}
