import { describe, expect, it } from "vitest";

import { formatClusterVersion } from "./clusterVersion";

describe("formatClusterVersion", () => {
  it("shows the roster and card sequences as announced", () => {
    expect(formatClusterVersion("4.2")).toBe("4.2");
    expect(formatClusterVersion(undefined)).toBe("");
  });
});
