// @vitest-environment jsdom
/** The operator's branding (Business Pack): what it changes on screen, and what it leaves. */
import { afterEach, describe, expect, it } from "vitest";
import { applyBranding, brand, brandArt, brandSubtitle, isBranded, productName, storageKey } from "./brand";
import { formatMessage } from "../i18n/locales";

afterEach(() => applyBranding(null));

describe("branding", () => {
  it("renames the product, its tagline, the tab and every message that names it", () => {
    const slug = brand.slug;
    applyBranding({
      custom: true,
      name: "Acme AI",
      tagline: "Private inference",
      images: { mark: "/api/public/branding/images/mark?v=1", logo_dark: "/api/public/branding/images/logo_dark?v=2" },
    });
    expect(isBranded()).toBe(true);
    expect(brand.name).toBe("Acme AI");
    expect(brandSubtitle()).toBe("PRIVATE INFERENCE");
    expect(document.title).toBe("Acme AI · Private inference");
    expect(brand.icon).toBe("/api/public/branding/images/mark?v=1");
    // The dark logo stands in for the light one when only one was given.
    expect(brand.logo.light).toBe("/api/public/branding/images/logo_dark?v=2");
    expect(brandArt("light")).toBe("/api/public/branding/images/logo_dark?v=2");
    expect(formatMessage("en", "about.pomUpToDate")).toBe("Acme AI is up to date.");
    expect(formatMessage("pt-BR", "about.pomUpToDate")).toBe("O Acme AI está atualizado.");
    // The browser's saved preferences keep their names.
    expect(brand.slug).toBe(slug);
    expect(storageKey("theme")).toBe(`${slug}.theme`);
  });

  it("goes back to the product without a branding", () => {
    applyBranding({ custom: true, name: "Acme AI" });
    applyBranding({ custom: false });
    expect(isBranded()).toBe(false);
    expect(brand.name).toBe(productName());
    expect(brandArt("dark")).toBeNull();
    expect(formatMessage("en", "about.pomUpToDate")).toBe("POM is up to date.");
  });
});
