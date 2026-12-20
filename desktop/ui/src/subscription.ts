type Target = { device: string; source: string; generation: number };

// Keep only generation floors, never observations. A model change within the
// same service does not create a new grant. Only authorized targets advance it.
export function subscriptionGuard() {
  const floors = new Map<string, number>();
  let active: { key: string; generation: number } | undefined;
  return (target: Target | null | undefined, connected: boolean) => {
    const valid =
      target &&
      Number.isSafeInteger(target.generation) &&
      target.generation >= 0;
    if (active && (!valid || !connected)) {
      floors.set(active.key, active.generation + 1);
      active = undefined;
    }
    if (!valid) return false;
    const key = JSON.stringify([target.device, target.source]);
    const floor = floors.get(key) ?? 0;
    if (target.generation < floor) return false;
    floors.set(key, connected ? target.generation : target.generation + 1);
    active = connected ? { key, generation: target.generation } : undefined;
    return connected;
  };
}
