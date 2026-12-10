import { describe, expect, it } from "vitest";
import { fakeCluster, fakePeer } from "../test/fixtures";
import { graphFromCluster } from "./networkGraph";
import { withDeploymentParts } from "./deploymentParts";

describe("withDeploymentParts", () => {
  it("adds every part not this machine's own as a canvas entry, by name only", () => {
    const self = fakeCluster([fakePeer({ node_id: "me", is_self: true })]);
    const view = {
      full: true,
      deployments: [{
        model: "m1",
        deploy_id: "d1",
        total_layers: 30,
        ready: true,
        parts: [
          { node_name: "ksia", start_layer: 0, end_layer: 14, ready: true },
          { node_name: "me-host", start_layer: 15, end_layer: 29, ready: true, own: true },
        ],
      }],
    };
    const shown = withDeploymentParts(self, view);
    expect(shown.peers).toHaveLength(2);
    const added = shown.peers[1];
    expect(added.short_id).toBe("ksia");
    expect(added.node).toBeNull();
    expect(added.route).toBeNull();
    expect(graphFromCluster(shown).byModel.m1?.map((range) => range.start_layer)).toEqual([0]);
  });

  it("leaves the cluster alone without parts", () => {
    const self = fakeCluster([fakePeer({ node_id: "me" })]);
    expect(withDeploymentParts(self, undefined)).toBe(self);
    expect(withDeploymentParts(self, { full: false, deployments: [{ model: "m1" }] })).toBe(self);
  });
});
