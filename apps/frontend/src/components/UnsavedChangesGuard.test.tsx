// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { useState } from "react";
import { MemoryRouter, Route, Routes, useNavigate, useSearchParams } from "react-router-dom";
import { afterEach, describe, expect, it } from "vitest";
import { LocaleProvider } from "../i18n/provider";
import { SaveBar } from "./ui";
import { UnsavedChangesGuard } from "./UnsavedChangesGuard";

function Form() {
  const [dirty, setDirty] = useState(false);
  const navigate = useNavigate();
  const [, setParams] = useSearchParams();
  return (
    <div>
      <button onClick={() => setDirty(true)}>edit</button>
      <button onClick={() => navigate("/other")}>go</button>
      <button onClick={() => setParams({ tab: "b" })}>tab</button>
      <SaveBar dirty={dirty} saveLabel="Save" onSave={() => setDirty(false)} />
    </div>
  );
}

function mount() {
  return render(
    <MemoryRouter initialEntries={["/form"]}>
      <LocaleProvider initialLocale="en">
        <UnsavedChangesGuard>
          <Routes>
            <Route path="/form" element={<Form />} />
            <Route path="/other" element={<p>other page</p>} />
          </Routes>
        </UnsavedChangesGuard>
      </LocaleProvider>
    </MemoryRouter>,
  );
}

describe("UnsavedChangesGuard", () => {
  afterEach(cleanup);

  it("leaves at once when nothing is unsaved", () => {
    mount();
    fireEvent.click(screen.getByText("go"));
    expect(screen.getByText("other page")).toBeTruthy();
  });

  it("asks before leaving a form with changes, and stays on Cancel", () => {
    mount();
    fireEvent.click(screen.getByText("edit"));
    fireEvent.click(screen.getByText("go"));
    expect(screen.getByText("Leave without saving?")).toBeTruthy();
    fireEvent.click(screen.getByText("Cancel"));
    expect(screen.queryByText("other page")).toBeNull();
    expect(screen.getByTestId("save-bar")).toBeTruthy();
  });

  it("leaves without saving when asked to", () => {
    mount();
    fireEvent.click(screen.getByText("edit"));
    fireEvent.click(screen.getByText("go"));
    fireEvent.click(screen.getByText("Leave without saving"));
    expect(screen.getByText("other page")).toBeTruthy();
  });

  it("lets a query change on the same page pass", () => {
    mount();
    fireEvent.click(screen.getByText("edit"));
    fireEvent.click(screen.getByText("tab"));
    expect(screen.queryByText("Leave without saving?")).toBeNull();
    expect(screen.getByTestId("save-bar")).toBeTruthy();
  });

  it("stops asking once the changes are saved", () => {
    mount();
    fireEvent.click(screen.getByText("edit"));
    fireEvent.click(screen.getByText("Save"));
    fireEvent.click(screen.getByText("go"));
    expect(screen.getByText("other page")).toBeTruthy();
  });
});
