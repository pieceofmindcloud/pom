// @vitest-environment jsdom
import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { LocaleProvider } from "../i18n/provider";
import { RouteRttLabel } from "./RouteRttLabel";

afterEach(cleanup);

describe("RouteRttLabel", () => {
  it("marks an estimated RTT and explains where it came from", () => {
    render(
      <LocaleProvider>
        <RouteRttLabel rttMs={30} estimated left={0} top={0} />
      </LocaleProvider>,
    );
    const label = screen.getByTestId("route-estimated-label");
    expect(label.textContent).toContain("RTT ~30.0 ms");
    expect(label.getAttribute("title")).toMatch(/estimated/i);
  });

  it("shows a measured RTT plainly", () => {
    render(
      <LocaleProvider>
        <RouteRttLabel rttMs={12} left={0} top={0} />
      </LocaleProvider>,
    );
    expect(screen.getByText("RTT 12.0 ms")).toBeTruthy();
    expect(screen.queryByTestId("route-estimated-label")).toBeNull();
  });
});
