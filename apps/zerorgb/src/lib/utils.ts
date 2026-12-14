export { cn } from "cn";

/** First thumb of a base-ui slider value, which is a number or an array of numbers. */
export function sliderValue(v: number | readonly number[]): number {
  return typeof v === "number" ? v : (v[0] ?? 0);
}
