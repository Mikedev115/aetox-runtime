export function boom(): never {
  throw new Error("nope");
}
boom();
