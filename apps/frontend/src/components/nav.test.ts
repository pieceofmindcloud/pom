import { describe, expect, it } from "vitest";
import { NAV, navFooterForProfile, navForProfile } from "./nav";

describe("navigation structure", () => {
  it("makes Models one entry, the search being the Hugging Face plugin's", () => {
    const models = NAV.find((section) => section.labelKey === "nav.models");

    expect(models?.to).toBe("/models");
    expect(models?.children).toBeUndefined();
    expect(NAV.flatMap((section) => [section.to, ...(section.children ?? []).map((child) => child.to)])).not.toContain(
      "/models/remote",
    );
    expect(NAV.some((section) => section.labelKey === "nav.shardedModels")).toBe(false);
    expect(NAV.flatMap((section) => section.children ?? []).some(
      (child) => child.to === "/shards/progress",
    )).toBe(false);
  });

  it("shows Deploy as a single entry that opens the deploy screen", () => {
    const deployments = NAV.find((section) => section.labelKey === "nav.deployments");

    expect(deployments?.to).toBe("/deploy");
    expect(deployments?.children).toBeUndefined();
    expect(NAV.some((section) => section.labelKey === "nav.deploy")).toBe(false);
  });

  it("has one Logs entry, the request logs; the deployment logs are a tab of it", () => {
    const logs = NAV.find((section) => section.labelKey === "nav.logs");

    expect(logs?.to).toBe("/logs");
    expect(logs?.children).toBeUndefined();
  });

  it("gives statistics its own top-level destination after logs", () => {
    const labels = NAV.map((section) => section.labelKey);
    expect(labels.indexOf("nav.statistics")).toBeGreaterThan(labels.indexOf("nav.logs"));
    expect(NAV.find((section) => section.labelKey === "nav.statistics")).toMatchObject({
      to: "/statistics",
    });
  });

  it("places Preferences under Settings", () => {
    const settings = NAV.find((section) => section.labelKey === "nav.settings");

    expect(settings?.children?.map((child) => [child.labelKey, child.to])).toContainEqual([
      "nav.preferences",
      "/config/preferences",
    ]);
  });

  it("places About as the final Settings item", () => {
    const settings = NAV.find((section) => section.labelKey === "nav.settings");

    expect(settings?.children?.at(-1)).toMatchObject({
      labelKey: "nav.about",
      to: "/config/about",
    });
  });

  it("gives the plugin catalog its own menu item, right before Documentation", () => {
    // The catalog is a storefront: it has a place of its own in the menu, outside
    // Settings, and the menus of the installed plugins come right after it.
    const labels = NAV.map((section) => section.labelKey);
    const plugins = NAV.find((section) => section.labelKey === "nav.plugins");
    expect(plugins?.to).toBe("/plugins");
    // Pieces (the apps of this machine as a desktop) sits right below Plugins.
    expect(labels.indexOf("nav.pieces")).toBe(labels.indexOf("nav.plugins") + 1);
    expect(labels.indexOf("nav.pieces")).toBe(labels.indexOf("nav.documentation") - 1);
    expect(NAV.find((section) => section.labelKey === "nav.pieces")?.to).toBe("/pieces");

    const settings = NAV.find((section) => section.labelKey === "nav.settings");
    const entries = settings?.children?.map((child) => [child.labelKey, child.to]);
    expect(entries).not.toContainEqual(["nav.plugins", "/plugins"]);
    expect(entries).toContainEqual(["nav.about", "/config/about"]);
  });

  it("keeps the network chat inside Networks and the wizard out of the menu", () => {
    expect(NAV.map((section) => section.labelKey)).not.toContain("nav.networkChat");
    expect(NAV.flatMap((section) => section.children ?? []).map((child) => child.labelKey)).not.toContain("nav.setupWizard");
  });

  /** With the Sharing screen gone, the connection key has its own entry, the admin's only. */
  it("offers the connection key to the admin only", () => {
    const leaves = (profile: "admin" | "worker" | "visitor") =>
      navForProfile(profile).flatMap((section) => (section.children ?? []).map((child) => child.to));
    expect(leaves("admin")).toContain("/config/keys/connection");
    expect(leaves("worker")).not.toContain("/config/keys/connection");
    expect(leaves("visitor")).not.toContain("/config/keys/connection");
  });
});

describe("navForProfile", () => {
  it("shows the administrator the whole menu", () => {
    // Logs is the POM's; without the Business Pack plugin, Statistics is its advertising entry.
    const labels = navForProfile("admin").map((s) => s.labelKey);
    expect(labels).toEqual(NAV.map((s) => s.labelKey)
      // A signed-in person's own keys: never a node profile's.
      .filter((label) => label !== "nav.myKeys")
      .map((label) => label === "nav.statistics" ? "nav.businessPack" : label));
    expect(navFooterForProfile("admin")).toEqual([]);
    expect(navFooterForProfile("worker")).toEqual([]);
  });

  it("removes deployment from the node, but preserves the Enterprise entries for discovery", () => {
    const labels = navForProfile("worker").map((s) => s.labelKey);
    expect(labels).not.toContain("nav.deploy");
    expect(labels).not.toContain("nav.deployments");
    expect(labels).toContain("nav.businessPack");
  });

  it("keeps the Enterprise surfaces for admin and node when the license is inactive", () => {
    expect(navForProfile("visitor", false).map((s) => s.labelKey)).not.toContain("nav.businessPack");
    expect(navForProfile("visitor", false).map((s) => s.labelKey)).not.toContain("nav.statistics");
    for (const profile of ["admin", "worker"] as const) {
      const sections = navForProfile(profile, false);
      const labels = sections.map((s) => s.labelKey);
      // Logs stays (cluster console, engine and service logs); Statistics is
      // the one advertising entry for the purchase.
      expect(sections.find((s) => s.labelKey === "nav.logs"), profile).toMatchObject({ to: "/logs" });
      expect(labels, profile).not.toContain("nav.statistics");
      expect(sections.find((s) => s.labelKey === "nav.businessPack"), profile)
        .toMatchObject({ to: "/statistics" });
    }
  });

  it("preserves on the node everything nobody restricted", () => {
    const sections = navForProfile("worker");
    const labels = sections.map((s) => s.labelKey);
    expect(labels).toContain("nav.dashboard");
    expect(labels).toContain("nav.chat");
    expect(labels).toContain("nav.models");
    expect(labels).toContain("nav.settings");
    expect(sections.find((s) => s.labelKey === "nav.models")?.to).toBe("/models");
  });

  it("keeps My Network, This machine and Settings as main menus", () => {
    const settings = navForProfile("worker").find((section) => section.labelKey === "nav.settings");
    const network = navForProfile("worker").find((section) => section.labelKey === "nav.network");
    const machine = navForProfile("worker").find((section) => section.labelKey === "nav.thisMachine");
    // My Network holds the own network's pages only.
    expect(network?.children?.map((child) => child.to)).toEqual([
      "/config/network",
      "/config/network/participants",
      "/config/administration",
    ]);
    // This machine holds what applies to it in every network.
    expect(machine?.children?.map((child) => child.labelKey)).toEqual([
      "nav.myMachine",
      "nav.joinedNetworks",
      "nav.apiKeys",
    ]);
    expect(machine?.children?.map((child) => child.to)).toEqual([
      "/config/my-machine",
      "/config/networks",
      "/config/keys/api",
    ]);
    expect(settings?.children?.map((child) => child.to)).toEqual([
      "/config/preferences",
      "/config/providers",
      "/config/mcp-servers",
      "/config/storage",
      "/config/appearance",
      "/config/preferences/admin",
      "/config/about",
    ]);

    const inferSettings = navForProfile("visitor");
    expect(inferSettings.some((section) => section.labelKey === "nav.network")).toBe(true);
    expect(inferSettings.flatMap((section) => section.children ?? []).some((child) => child.to === "/config/network/participants")).toBe(false);
  });

  it("leaves the network in the main menu of infer and moves docs/config to the footer", () => {
    expect(navForProfile("visitor").map((section) => section.labelKey)).toEqual([
      "nav.cloud",
      // The Dashboard: what the admin opens to visitors (need-to-know workers).
      "nav.dashboard",
      "nav.plugins",
      "nav.pieces",
      "nav.network",
      "nav.thisMachine",
    ]);
    expect(navFooterForProfile("visitor").map((item) => [item.labelKey, item.to])).toEqual([
      ["nav.documentation", "/documentation"],
      ["nav.settings", "/config/preferences"],
    ]);
  });


  /** Filtering must not rewrite `NAV`: the other profile's menu would come out pruned. */
  it("does not modify the source table", () => {
    const before = JSON.stringify(NAV.map((s) => (s.children ?? []).map((c) => c.to)));
    navForProfile("worker");
    expect(JSON.stringify(NAV.map((s) => (s.children ?? []).map((c) => c.to)))).toBe(before);
  });
});

describe("screens still in development", () => {
  const routes = (devMode: boolean, profile: "admin" | "visitor") =>
    navForProfile(profile, true, { devMode }).flatMap((section) => [section.to, ...(section.children ?? []).map((child) => child.to)]);

  it("shows Payments and Credit only in development mode", () => {
    expect(routes(false, "admin")).not.toContain("/config/payments");
    expect(routes(true, "admin")).toContain("/config/payments");
    expect(routes(false, "visitor")).not.toContain("/config/credit");
  });
});
