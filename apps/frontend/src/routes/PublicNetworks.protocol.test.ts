// @vitest-environment jsdom
import { describe, expect, it } from "vitest";
import { protocolGap, protocolIncompatible, protocolTip } from "./PublicNetworks";

const t = (key: string, values?: Record<string, string | number>) => `${key} ${JSON.stringify(values ?? {})}`;

describe("protocolGap", () => {
  it("tells a network on a newer or older protocol from a compatible one", () => {
    expect(protocolGap(2, 2)).toBeNull();
    expect(protocolGap(3, 2)).toBe("newer");
    expect(protocolGap(1, 2)).toBe("older");
    expect(protocolGap(1, undefined)).toBeNull();
  });

  it("calls a listing without a protocol unknown, not older, and still joinable", () => {
    // A relay or member on an earlier build drops the field from a current network.
    expect(protocolGap(undefined, 2)).toBe("unknown");
    expect(protocolGap(0, 2)).toBe("unknown");
    expect(protocolIncompatible("unknown")).toBe(false);
    expect(protocolIncompatible("older")).toBe(true);
    expect(protocolIncompatible("newer")).toBe(true);
  });
});

describe("protocolTip", () => {
  it("names both protocols when they differ, and nothing when they match", () => {
    expect(protocolTip(t, 1, 2)).toBe('publicNetworks.protocolTip {"ours":2,"theirs":1}');
    expect(protocolTip(t, 0, 2)).toBe('publicNetworks.protocolUnknownTip {"ours":2}');
    expect(protocolTip(t, 2, 2)).toBeUndefined();
  });
});
