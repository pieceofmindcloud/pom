/**
 * The machine backup: making one on My Machine, restoring one on the first
 * run wizard. The node seals and opens the file (`crates/node/src/machine_backup.rs`);
 * this screen only carries the passphrase, the password and the file.
 */
import { useState, type FormEvent } from "react";
import { Archive, TriangleAlert } from "lucide-react";
import { api, ApiError } from "../lib/api";
import { brand } from "../lib/brand";
import { useI18n } from "../i18n/provider";
import { Button, Field, Footnote, Input, Panel, PanelHeader } from "./ui";

/** The node's own floor for a passphrase (`MIN_PASSPHRASE_CHARS`). */
export const MIN_PASSPHRASE = 12;

export interface BackupStatus {
  last_at: number | null;
  stale: boolean;
}

/** The refusal code a backup route answered, if any. */
export function backupReason(error: unknown): string | null {
  if (error instanceof ApiError && error.body && typeof error.body === "object") {
    const reason = (error.body as { reason?: unknown }).reason;
    return typeof reason === "string" ? reason : null;
  }
  return null;
}

function saveFile(content: unknown) {
  const url = URL.createObjectURL(new Blob([JSON.stringify(content, null, 2)], { type: "application/json;charset=utf-8" }));
  const link = document.createElement("a");
  link.href = url;
  link.download = `${brand.slug}-machine-backup.json`;
  link.click();
  URL.revokeObjectURL(url);
}

/** My Machine's "Back up this machine" card. */
export function MachineBackupPanel({ status, onMade }: { status: BackupStatus | undefined; onMade: () => void }) {
  const { t } = useI18n();
  const [passphrase, setPassphrase] = useState("");
  const [repeat, setRepeat] = useState("");
  const [password, setPassword] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const long = passphrase.length >= MIN_PASSPHRASE;
  const same = passphrase === repeat;
  const ready = long && same && password.length > 0;

  async function make(event: FormEvent) {
    event.preventDefault();
    if (!ready || busy) return;
    setBusy(true);
    setError(null);
    try {
      const file = await api.post<unknown>("/api/ui/machine/backup", { passphrase, password });
      saveFile(file);
      setPassphrase("");
      setRepeat("");
      setPassword("");
      onMade();
    } catch (e) {
      const reason = backupReason(e);
      setError(reason ? t(`backup.reason.${reason}`) : t("backup.failed"));
    } finally {
      setBusy(false);
    }
  }

  const last = status?.last_at ? new Date(status.last_at * 1000).toLocaleString() : null;
  return (
    <Panel data-testid="machine-backup">
      <PanelHeader
        title={
          <span className="inline-flex items-center gap-2">
            {t("backup.title")}
            {status?.stale && <span className="h-2 w-2 rounded-full bg-amber" data-testid="machine-backup-stale" title={t("backup.stale")} />}
          </span>
        }
        subtitle={last ? t(status?.stale ? "backup.lastStale" : "backup.last", { date: last }) : t("backup.never")}
      />
      <form className="space-y-3 px-5 py-4" onSubmit={(event) => void make(event)}>
        <p className="text-xs leading-relaxed text-muted">{t("backup.detail")}</p>
        <p className="flex items-start gap-2 rounded-xl border border-amber/40 bg-amber/10 px-3 py-2.5 text-xs leading-relaxed text-amber" role="note">
          <TriangleAlert className="mt-0.5 h-4 w-4 shrink-0" aria-hidden="true" />
          <span>{t("backup.warning")}</span>
        </p>
        <div className="grid gap-3 sm:grid-cols-3">
          <Field label={t("backup.passphrase")} hint={t("backup.passphraseHint", { count: MIN_PASSPHRASE })}>
            <Input type="password" autoComplete="new-password" data-testid="backup-passphrase" value={passphrase} onChange={(e) => setPassphrase(e.target.value)} />
          </Field>
          <Field label={t("backup.repeat")} hint={repeat && !same ? t("backup.mismatch") : undefined}>
            <Input type="password" autoComplete="new-password" data-testid="backup-repeat" value={repeat} onChange={(e) => setRepeat(e.target.value)} />
          </Field>
          <Field label={t("backup.password")}>
            <Input type="password" autoComplete="current-password" data-testid="backup-password" value={password} onChange={(e) => setPassword(e.target.value)} />
          </Field>
        </div>
        {error && <p className="text-xs text-rose" role="alert">{error}</p>}
        <div className="flex items-center justify-between gap-3">
          <Footnote icon={<Archive className="h-3.5 w-3.5" />}>{t("backup.contents")}</Footnote>
          <Button type="submit" variant="primary" loading={busy} disabled={!ready} data-testid="backup-make">
            {t("backup.make")}
          </Button>
        </div>
      </form>
    </Panel>
  );
}

/**
 * The first run wizard's restore: a backup file and its passphrase. On
 * success the node restarts as the restored machine, so the page waits for
 * it and reloads.
 */
export function RestoreBackup({ onCancel }: { onCancel: () => void }) {
  const { t } = useI18n();
  const [file, setFile] = useState<File | null>(null);
  const [passphrase, setPassphrase] = useState("");
  const [busy, setBusy] = useState(false);
  const [restarting, setRestarting] = useState(false);
  const [error, setError] = useState<string | null>(null);

  async function restore(event: FormEvent) {
    event.preventDefault();
    if (!file || !passphrase || busy) return;
    setBusy(true);
    setError(null);
    try {
      let backup: unknown;
      try {
        backup = JSON.parse(await file.text());
      } catch {
        setError(t("backup.reason.backup_unreadable"));
        return;
      }
      await api.post("/api/ui/machine/restore", { backup, passphrase });
      setRestarting(true);
      window.setTimeout(() => window.location.reload(), 4000);
    } catch (e) {
      const reason = backupReason(e);
      setError(reason ? t(`backup.reason.${reason}`) : t("backup.failed"));
    } finally {
      setBusy(false);
    }
  }

  if (restarting) {
    return (
      <div data-testid="restore-restarting">
        <h1 className="font-display text-xl font-semibold text-fg">{t("backup.restoredTitle")}</h1>
        <p className="mt-2 text-sm leading-relaxed text-muted">{t("backup.restoredDetail")}</p>
      </div>
    );
  }

  return (
    <form onSubmit={(event) => void restore(event)} data-testid="restore-backup">
      <h1 className="font-display text-xl font-semibold text-fg">{t("backup.restoreTitle")}</h1>
      <p className="mt-2 text-sm leading-relaxed text-muted">{t("backup.restoreDetail")}</p>
      <p className="mt-4 flex items-start gap-2 rounded-xl border border-amber/40 bg-amber/10 px-3 py-2.5 text-xs leading-relaxed text-amber" role="note">
        <TriangleAlert className="mt-0.5 h-4 w-4 shrink-0" aria-hidden="true" />
        <span>{t("backup.restoreWarning")}</span>
      </p>
      <label className="mt-5 block text-xs font-semibold uppercase tracking-wider text-muted" htmlFor="restore-file">
        {t("backup.file")}
      </label>
      <input
        id="restore-file"
        data-testid="restore-file"
        type="file"
        accept="application/json,.json"
        className="mt-2 block w-full text-sm text-muted"
        onChange={(event) => setFile(event.target.files?.[0] ?? null)}
      />
      <label className="mt-4 block text-xs font-semibold uppercase tracking-wider text-muted" htmlFor="restore-passphrase">
        {t("backup.passphrase")}
      </label>
      <input
        id="restore-passphrase"
        data-testid="restore-passphrase"
        type="password"
        autoComplete="off"
        className="pom-login-input mt-2 w-full !text-left"
        value={passphrase}
        onChange={(event) => setPassphrase(event.target.value)}
      />
      {error && <p className="pom-login-error mt-3" role="alert">{error}</p>}
      <footer className="pom-setup-footer">
        <button type="button" className="pom-setup-ghost" onClick={onCancel}>
          {t("backup.back")}
        </button>
        <button type="submit" className="pom-login-button" disabled={busy || !file || !passphrase} data-testid="restore-submit">
          {busy && <span className="pom-login-spinner" aria-hidden="true" />}
          {t("backup.restore")}
        </button>
      </footer>
    </form>
  );
}
