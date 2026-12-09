export function acknowledgment(broken) {
  let count = 0;
  return {
    actions: { ack() { count++; return !broken || count === 1; } },
    observe: () => ({ acknowledged: true }),
  };
}
