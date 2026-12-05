import { describe, expect, test } from "bun:test";
import { parseDisabled, switchCaption, toggled } from "./switches";

describe("the userscript's switches", () => {
  test("read only a bounded list of ids", () => {
    expect([...parseDisabled(["a", "b", "a"])]).toEqual(["a", "b"]);
    expect(parseDisabled("a").size).toBe(0);
    expect(parseDisabled({ length: 1, 0: "a" }).size).toBe(0);
    expect(parseDisabled(undefined).size).toBe(0);
    expect([...parseDisabled([1, null, {}, "", "x".repeat(101), "ok"])]).toEqual(["ok"]);
    expect(parseDisabled(Array.from({ length: 5000 }, (_, i) => `id${i}`)).size).toBe(2000);
  });

  test("turn an Activity off, and back on, without touching the rest", () => {
    const off = toggled(new Set(["a"]), "b");
    expect([...off].sort()).toEqual(["a", "b"]);
    expect([...toggled(off, "a")]).toEqual(["b"]);
  });

  test("a caption says what the click does", () => {
    expect(switchCaption("YouTube", false)).toBe("Parousia: turn off YouTube");
    expect(switchCaption("YouTube", true)).toBe("Parousia: turn on YouTube");
    expect(switchCaption("x".repeat(100), false).length).toBeLessThan(80);
  });
});
