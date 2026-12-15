import { describe, expect, it } from "vitest";
import type { Cut } from "@marz/format";
import { startIndex } from "./reviewOrder";

const cut = (id: string, s: number, e: number): Cut => ({ id, startUs: s, endUs: e, origin: "ai", reason: "silence" }) as Cut;

describe("review queue start", () => {
  const cuts = [cut("a", 0, 1_000_000), cut("b", 5_000_000, 6_000_000), cut("c", 9_000_000, 9_500_000)];
  it("opens on the first cut that ends after the playhead", () => {
    expect(startIndex(cuts, 0)).toBe(0);
    expect(startIndex(cuts, 5_500_000)).toBe(1);
    expect(startIndex(cuts, 7_000_000)).toBe(2);
  });
  it("opens on the first cut when the playhead is past them all", () => {
    expect(startIndex(cuts, 20_000_000)).toBe(0);
  });
});
