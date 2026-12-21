// @vitest-environment jsdom
/**
 * The backup card sends the passphrase and the panel password and saves the
 * file the node answers; the restore sends the file and its passphrase and
 * names the node's refusal.
 */
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { MachineBackupPanel, RestoreBackup } from "./MachineBackup";
import { LocaleProvider } from "../i18n/provider";

// jsdom's File has no `text()`; the browser's does.
if (!("text" in File.prototype)) {
  Object.defineProperty(File.prototype, "text", {
    value(this: File) {
      return new Promise<string>((resolve, reject) => {
        const reader = new FileReader();
        reader.onload = () => resolve(String(reader.result));
        reader.onerror = () => reject(reader.error);
        reader.readAsText(this);
      });
    },
  });
}

function serve(answer: (path: string, body: unknown) => [number, unknown]) {
  const mock = vi.fn(async (url: RequestInfo | URL, init?: RequestInit) => {
    const [status, body] = answer(String(url), init?.body ? JSON.parse(String(init.body)) : null);
    return new Response(JSON.stringify(body), { status, headers: { "Content-Type": "application/json" } });
  });
  vi.stubGlobal("fetch", mock);
  return mock;
}

function inEnglish(node: React.ReactNode) {
  return render(<LocaleProvider initialLocale="en">{node}</LocaleProvider>);
}

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

describe("MachineBackupPanel", () => {
  it("makes a backup once the passphrase is long, repeated and the password typed", async () => {
    const fetch = serve(() => [200, { version: 1 }]);
    const made = vi.fn();
    vi.stubGlobal("URL", Object.assign(URL, { createObjectURL: () => "blob:x", revokeObjectURL: () => undefined }));
    inEnglish(<MachineBackupPanel status={{ last_at: null, stale: false }} onMade={made} />);
    expect(screen.getByText("No backup made yet.")).toBeTruthy();

    const button = screen.getByTestId("backup-make") as HTMLButtonElement;
    fireEvent.change(screen.getByTestId("backup-passphrase"), { target: { value: "short" } });
    fireEvent.change(screen.getByTestId("backup-repeat"), { target: { value: "short" } });
    fireEvent.change(screen.getByTestId("backup-password"), { target: { value: "admin" } });
    expect(button.disabled).toBe(true);

    fireEvent.change(screen.getByTestId("backup-passphrase"), { target: { value: "a long passphrase" } });
    fireEvent.change(screen.getByTestId("backup-repeat"), { target: { value: "a long passphrase" } });
    expect(button.disabled).toBe(false);
    fireEvent.click(button);

    await waitFor(() => expect(made).toHaveBeenCalled());
    const [path, init] = fetch.mock.calls[0];
    expect(String(path)).toContain("/api/ui/machine/backup");
    expect(JSON.parse(String(init?.body))).toEqual({ passphrase: "a long passphrase", password: "admin" });
  });

  it("names a wrong password and marks a stale backup", async () => {
    serve(() => [403, { reason: "password_wrong", error: "the panel password is wrong" }]);
    inEnglish(<MachineBackupPanel status={{ last_at: 1_700_000_000, stale: true }} onMade={() => undefined} />);
    expect(screen.getByTestId("machine-backup-stale")).toBeTruthy();
    fireEvent.change(screen.getByTestId("backup-passphrase"), { target: { value: "a long passphrase" } });
    fireEvent.change(screen.getByTestId("backup-repeat"), { target: { value: "a long passphrase" } });
    fireEvent.change(screen.getByTestId("backup-password"), { target: { value: "nope" } });
    fireEvent.click(screen.getByTestId("backup-make"));
    expect(await screen.findByText("The panel password is wrong.")).toBeTruthy();
  });
});

describe("RestoreBackup", () => {
  function choose(content: string) {
    const file = new File([content], "pom-machine-backup.json", { type: "application/json" });
    fireEvent.change(screen.getByTestId("restore-file"), { target: { files: [file] } });
    fireEvent.change(screen.getByTestId("restore-passphrase"), { target: { value: "a long passphrase" } });
    fireEvent.click(screen.getByTestId("restore-submit"));
  }

  it("sends the file and the passphrase, then waits for the restart", async () => {
    const fetch = serve(() => [200, { restored: true, restart: true }]);
    inEnglish(<RestoreBackup onCancel={() => undefined} />);
    choose(JSON.stringify({ version: 1 }));
    expect(await screen.findByTestId("restore-restarting")).toBeTruthy();
    const [path, init] = fetch.mock.calls[0];
    expect(String(path)).toContain("/api/ui/machine/restore");
    expect(JSON.parse(String(init?.body))).toEqual({ backup: { version: 1 }, passphrase: "a long passphrase" });
  });

  it("says the backup could not be opened", async () => {
    const fetch = serve(() => [400, { reason: "backup_unreadable" }]);
    inEnglish(<RestoreBackup onCancel={() => undefined} />);
    choose(JSON.stringify({ version: 1 }));
    expect(await screen.findByText(/wrong passphrase or damaged file/)).toBeTruthy();
    expect(fetch).toHaveBeenCalledTimes(1);
  });

  it("refuses a file that is not JSON without asking the node", async () => {
    const fetch = serve(() => [200, {}]);
    inEnglish(<RestoreBackup onCancel={() => undefined} />);
    choose("not json");
    expect(await screen.findByText(/wrong passphrase or damaged file/)).toBeTruthy();
    expect(fetch).not.toHaveBeenCalled();
  });
});
