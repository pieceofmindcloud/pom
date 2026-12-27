import clsx from "clsx";
import { lazy, Suspense, useEffect, useRef, useState, type ContextType } from "react";
import { AnimatePresence, motion } from "framer-motion";
import { UnsavedChangesGuard } from "./components/UnsavedChangesGuard";
import { MemoryRouter, Navigate, Route, Routes, UNSAFE_LocationContext, useLocation, useNavigate } from "react-router-dom";
import { InlineWindowProvider } from "./lib/inlineWindow";
import { canAccessRoute, homeRoute, isEnterprisePath } from "./lib/access";
import { hasLogsHub, isLogsHubPath, logsHome, pluginServesLogs } from "./lib/logsHub";
import {
  api,
  clearAdminAccessToken,
  onAdminSessionLost,
  setAdminAccessToken,
} from "./lib/api";
import { useProfile } from "./lib/profile";
import { ChatSessionProvider } from "./lib/chatStore";
import { useAdminSurface, useNode, useNodeNames, usePluginUi, useViewRevisionRefresh } from "./lib/queries";
import { pluginUiSnapshot, resolvePluginRoute, setPluginUi } from "./lib/pluginUi";
import { PluginScreen } from "./components/PluginScreen";
import { LogsTabs } from "./components/LogsTabs";
import { Dock } from "./components/pieces/Dock";
import { DemoChatWindow } from "./components/pieces/DemoChatWindow";
import { WindowLayer, WindowsProvider } from "./components/pieces/windows";
import { DeployTabs } from "./components/DeployTabs";
import { ShellWallpaper } from "./components/pieces/WallpaperView";
import { isWindowFrame } from "./lib/windowFrame";
import { PiecesProvider } from "./components/pieces/PiecesProvider";
import { SEE_THROUGH, SettingsWindow } from "./components/pieces/SettingsWindow";
import { WindowLeadInset } from "./components/pieces/WindowLeadInset";
import { PluginLoading } from "./components/PluginLoading";
import { PluginBridge, PluginContextBridge } from "./components/PluginBridge";
import { ShellOverlay } from "./components/ShellOverlay";
import { syncPluginCatalogs } from "./lib/pluginI18n";
import { ErrorBoundary } from "./components/ErrorBoundary";
import { Sidebar } from "./components/Sidebar";
import { Topbar } from "./components/Topbar";
import { FirstRunGuide } from "./components/FirstRunGuide";
import { ChangePassword } from "./components/ChangePassword";
import { FirstRunWizard, useFirstRunWizard } from "./components/FirstRunWizard";
import { EnterpriseFeatureShowcase } from "./components/EnterpriseFeatureShowcase";
import { useI18n } from "./i18n/provider";
import type { AdminAccessStatus } from "./lib/types";
import { isDemoUser, isUserSession, loadSession } from "./lib/session";
import { modelSearchRoute } from "./lib/modelSearch";
import { DemoExpiredNotice, DemoNetwork, guestHold, startGuestVisit, DemoQueue, DemoWelcome, useDemoSeat, useQueueReload } from "./components/DemoMode";
import pomMark from "./assets/pom-mark-dark.png";
import { brand, brandArt, brandSubtitle, isBranded } from "./lib/brand";
import { BrandLanguageSwitch } from "./components/BrandLanguageSwitch";
import { Panel, PanelHeader } from "./components/ui";


/** Where the operator page probes from: the first path segment, never the app's own mount. */
function operatorBase(): string | null {
  // `main.tsx` moves an address outside the basename under `/admin-ui`, so
  // the operator path arrives as `/admin-ui/<path>`.
  let path = window.location.pathname.replace(/\/+$/, "");
  if (path === "/admin-ui" || path.startsWith("/admin-ui/")) path = path.slice("/admin-ui".length);
  if (!path || path.split("/").length !== 2) return null;
  return path;
}

function AdminAccessGate({ onAuthenticated }: { onAuthenticated: () => void }) {
  const { t } = useI18n();
  const [draft, setDraft] = useState("");
  const [busy, setBusy] = useState(false);
  const [failed, setFailed] = useState(false);
  const [waitSeconds, setWaitSeconds] = useState<number | null>(null);
  const [access, setAccess] = useState<AdminAccessStatus | null>(null);
  /** `null` until probed; a path when this page is the operator path. */
  const [operatorPath, setOperatorPath] = useState<string | null | undefined>(undefined);
  const formRef = useRef<HTMLFormElement>(null);

  useEffect(() => {
    let live = true;
    void api
      .get<AdminAccessStatus>("/api/access", { auth: false })
      .then((value) => live && setAccess(value))
      .catch(() => undefined);
    const base = operatorBase();
    if (!base) {
      setOperatorPath(null);
    } else {
      void fetch(`${base}/login`, { credentials: "same-origin" })
        .then((response) => live && setOperatorPath(response.status === 204 ? base : null))
        .catch(() => live && setOperatorPath(null));
    }
    return () => {
      live = false;
    };
  }, []);

  const providers = access?.auth_providers ?? [];
  /** `DEMO_NO_AUTH`: why this guest stays here instead of going in. */
  const [hold] = useState(guestHold);
  const guestUrl = access?.guest_url;
  // A visit that could not open (a full demonstration among the causes) tries again by itself.
  useQueueReload(Boolean(guestUrl && hold && "stuck" in hold && !operatorPath), () => guestUrl && startGuestVisit(guestUrl));
  useEffect(() => {
    if (guestUrl && !hold && !operatorPath) startGuestVisit(guestUrl);
  }, [guestUrl, hold, operatorPath]);

  /** Shakes the form on a refused password, except with reduced motion. */
  function shake() {
    const form = formRef.current;
    if (!form || typeof form.animate !== "function") return;
    if (window.matchMedia?.("(prefers-reduced-motion: reduce)").matches) return;
    form.animate(
      [
        { transform: "translateX(0)" },
        { transform: "translateX(-9px)" },
        { transform: "translateX(8px)" },
        { transform: "translateX(-5px)" },
        { transform: "translateX(3px)" },
        { transform: "translateX(0)" },
      ],
      { duration: 420, easing: "cubic-bezier(.36,.07,.19,.97)" },
    );
  }

  async function authenticate(event: React.FormEvent) {
    event.preventDefault();
    if (!draft) {
      setFailed(true);
      shake();
      return;
    }
    setBusy(true);
    setFailed(false);
    setWaitSeconds(null);
    if (operatorPath) {
      // The operator path opens the session itself (cookie); the password
      // never becomes a header the rest of the app would send.
      try {
        const response = await fetch(`${operatorPath}/login`, {
          method: "POST",
          credentials: "same-origin",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({ password: draft }),
        });
        if (response.status === 204) {
          window.location.assign("/");
          return;
        }
        if (response.status === 429) {
          const body = (await response.json().catch(() => ({}))) as { retry_after_secs?: number };
          setWaitSeconds(body.retry_after_secs ?? 60);
        }
        setFailed(true);
        shake();
      } catch {
        setFailed(true);
        shake();
      } finally {
        setBusy(false);
      }
      return;
    }
    setAdminAccessToken(draft);
    try {
      await api.get("/api/ui/node", { auth: false });
      onAuthenticated();
    } catch {
      clearAdminAccessToken();
      setFailed(true);
      shake();
    } finally {
      setBusy(false);
    }
  }

  // With sign-in providers, the public login shows only them: the password
  // form exists only at the operator path, which nothing here names.
  const showProviders = providers.length > 0 && !operatorPath;

  // Same visual signature as the pieceofmind.cloud home page: the floating
  // dark panel with the brand, over the theme background.
  return (
    <main className="pom-login">
      {/* The language comes from the browser (English for those not using Portuguese); the
          flags switch instantly, as on the site's home page. */}
      <BrandLanguageSwitch />
      <section className="pom-login-panel">
        <img className="pom-login-mark" src={brandArt("dark") ?? pomMark} alt={isBranded() ? brand.name : "POM"} width={815} height={320} />
        <p className="pom-login-sub">{brandSubtitle()}</p>
        {/* A piece of mind traveling between machines: decorative. */}
        <span className="pom-login-link" aria-hidden="true"><i /><i /><i /></span>
        {guestUrl && !operatorPath ? (
          // Without sign-in only the animation shows while the visit opens;
          // a visit that ran out says so and stays here.
          hold && (
            <p role="status" className="pom-login-error" data-testid="demo-guest-hold">
              {"cooldownSecs" in hold
                ? t("demo.guestCooldown", { minutes: Math.max(1, Math.ceil(hold.cooldownSecs / 60)) })
                : "signedOut" in hold
                  ? (
                    <>
                      {t("demo.signedOut")}{" "}
                      <a className="underline" href={guestUrl} onClick={(event) => { event.preventDefault(); startGuestVisit(guestUrl); }}>
                        {t("demo.newVisit")}
                      </a>
                    </>
                  )
                : "stuck" in hold
                  ? (
                    <>
                      {t("demo.guestStuck")}{" "}
                      <a className="underline" href={guestUrl} onClick={(event) => { event.preventDefault(); startGuestVisit(guestUrl); }}>
                        {t("demo.guestRetry")}
                      </a>
                    </>
                  )
                  : t("demo.guestExpired")}
            </p>
          )
        ) : operatorPath === undefined && !access ? null : showProviders ? (
          <div className="pom-login-form">
            {providers.map((provider) => (
              <a
                key={`${provider.plugin}:${provider.id}`}
                className="pom-login-button"
                href={provider.start_url}
                data-provider={provider.id}
              >
                {t("accessGate.signInWith", { provider: provider.label })}
              </a>
            ))}
            {access?.demo_mode && <DemoExpiredNotice />}
          </div>
        ) : (
          <form ref={formRef} className="pom-login-form" autoComplete="on" onSubmit={(event) => void authenticate(event)}>
            {operatorPath && <p className="pom-login-error" style={{ opacity: 0.8 }}>{t("accessGate.operatorSubtitle")}</p>}
            <label className="sr-only" htmlFor="admin-access-password">{t("accessGate.passwordLabel")}</label>
            <input
              autoFocus
              className="pom-login-input"
              type="password"
              name="password"
              id="admin-access-password"
              value={draft}
              placeholder={t("accessGate.passwordPlaceholder")}
              onChange={(event) => setDraft(event.target.value)}
              aria-label={t("accessGate.passwordLabel")}
              aria-invalid={failed || undefined}
              autoComplete="current-password"
            />
            <button className="pom-login-button" type="submit" disabled={busy}>
              {busy ? <span className="pom-login-spinner" aria-hidden="true" /> : null}
              {t("accessGate.submit")}
            </button>
            {failed && (
              <p role="alert" className="pom-login-error">
                {waitSeconds !== null
                  ? t("accessGate.tooManyAttempts", { seconds: waitSeconds })
                  : t("accessGate.passwordInvalid")}
              </p>
            )}
          </form>
        )}
      </section>
    </main>
  );
}

function AdminLocalOnly() {
  return (
    <main className="flex min-h-full items-center justify-center bg-ink px-5 py-10 text-center">
      <section className="max-w-2xl">
        <p className="mb-8 text-2xl font-semibold text-fg">POM</p>
        <p className="text-base leading-relaxed text-muted">
          This administrative interface is available only through the local address{" "}
          <strong>127.0.0.1</strong> on this machine, not through its network IP address or the
          internet.
        </p>
        <p className="mt-4 text-base leading-relaxed text-muted" lang="pt-BR">
          Esta interface administrativa está disponível apenas pelo endereço local{" "}
          <strong>127.0.0.1</strong> desta máquina, não pelo IP de rede nem pela internet.
        </p>
      </section>
    </main>
  );
}

function AdminAccessUnavailable() {
  const { t } = useI18n();
  return (
    <div className="flex min-h-full items-center justify-center bg-ink px-5 py-10">
      <Panel className="w-full max-w-md">
        <PanelHeader
          eyebrow={t("accessGate.eyebrow")}
          title={t("accessGate.unavailableTitle")}
          subtitle={t("accessGate.unavailable")}
        />
      </Panel>
    </div>
  );
}

/**
 * Route modules are loaded on demand so the dashboard does not pay for every
 * screen, editor and visualization before the operator opens it.
 */
export const routeLoaders = {
  publicNetworks: () => import("./routes/PublicNetworks").then(({ PublicNetworks }) => PublicNetworks),
  chat: () => import("./routes/Chat").then(({ Chat }) => Chat),
  dashboard: () => import("./routes/Dashboard").then(({ Dashboard }) => Dashboard),
  logsConsole: () => import("./routes/LogsConsole").then(({ LogsConsole }) => LogsConsole),
  pieces: () => import("./routes/Pieces").then(({ Pieces }) => Pieces),
  logSource: () => import("./routes/LogSource").then(({ LogSource }) => LogSource),
  plugins: () => import("./routes/Plugins").then(({ Plugins }) => Plugins),
  modelPaths: () => import("./routes/ModelPaths").then(({ ModelPaths }) => ModelPaths),
  networkSettings: () => import("./routes/NetworkSettings").then(({ NetworkSettings }) => NetworkSettings),
  networkParticipants: () => import("./routes/NetworkSettings").then(({ NetworkParticipants }) => NetworkParticipants),
  myMachine: () => import("./routes/MyMachine").then(({ MyMachine }) => MyMachine),
  joinedNetworks: () => import("./routes/JoinedNetwork").then(({ JoinedNetworks }) => JoinedNetworks),
  joinedNetwork: () => import("./routes/JoinedNetwork").then(({ JoinedNetwork }) => JoinedNetwork),
  myCredit: () => import("./routes/MyCredit").then(({ MyCredit }) => MyCredit),
  payments: () => import("./routes/Payments").then(({ Payments }) => Payments),
  myBudget: () => import("./routes/MyBudget").then(({ MyBudget }) => MyBudget),
  myKeys: () => import("./routes/MyKeys").then(({ MyKeys }) => MyKeys),
  providers: () => import("./routes/Providers").then(({ Providers }) => Providers),
  mcpServers: () => import("./routes/McpServers").then(({ McpServers }) => McpServers),
  adminAuthority: () => import("./routes/AdminAuthority").then(({ AdminAuthority }) => AdminAuthority),
  preferences: () => import("./routes/Preferences").then(({ Preferences }) => Preferences),
  about: () => import("./routes/About").then(({ About }) => About),
  appearance: () => import("./routes/Appearance").then(({ Appearance }) => Appearance),
  notFound: () => import("./routes/NotFound").then(({ NotFound }) => NotFound),
  deployModel: () => import("./routes/DeployModel").then(({ DeployModel }) => DeployModel),
  deployments: () => import("./routes/Deployments").then(({ Deployments }) => Deployments),
  sliceModels: () => import("./routes/SliceModels").then(({ SliceModels }) => SliceModels),
  tokenKeys: () => import("./routes/Keys").then(({ TokenKeys }) => TokenKeys),
  connectionKeys: () => import("./routes/Keys").then(({ ConnectionKeys }) => ConnectionKeys),
  transfers: () => import("./routes/Transfers").then(({ Transfers }) => Transfers),
  wholeModels: () => import("./routes/WholeModels").then(({ WholeModels }) => WholeModels),
  documentation: () => import("./routes/Documentation").then(({ Documentation }) => Documentation),
  forbidden: () => import("./routes/Forbidden").then(({ Forbidden }) => Forbidden),
};

function lazyRoute<T extends React.ComponentType<any>>(loader: () => Promise<T>) {
  return lazy(() => loader().then((Component) => ({ default: Component })));
}

const PublicNetworks = lazyRoute(routeLoaders.publicNetworks);
const Chat = lazyRoute(routeLoaders.chat);
const MyKeys = lazyRoute(routeLoaders.myKeys);
const Providers = lazyRoute(routeLoaders.providers);
const McpServers = lazyRoute(routeLoaders.mcpServers);
const Dashboard = lazyRoute(routeLoaders.dashboard);
const LogsConsole = lazyRoute(routeLoaders.logsConsole);
const Pieces = lazyRoute(routeLoaders.pieces);
const LogSource = lazyRoute(routeLoaders.logSource);
const Plugins = lazyRoute(routeLoaders.plugins);
const ModelPaths = lazyRoute(routeLoaders.modelPaths);
const NetworkSettings = lazyRoute(routeLoaders.networkSettings);
const NetworkParticipants = lazyRoute(routeLoaders.networkParticipants);
const MyMachine = lazyRoute(routeLoaders.myMachine);
const JoinedNetworks = lazyRoute(routeLoaders.joinedNetworks);
const JoinedNetwork = lazyRoute(routeLoaders.joinedNetwork);
const MyCredit = lazyRoute(routeLoaders.myCredit);
const Payments = lazyRoute(routeLoaders.payments);
const MyBudget = lazyRoute(routeLoaders.myBudget);
const AdminAuthority = lazyRoute(routeLoaders.adminAuthority);
const Preferences = lazyRoute(routeLoaders.preferences);
const About = lazyRoute(routeLoaders.about);
const Appearance = lazyRoute(routeLoaders.appearance);
const NotFound = lazyRoute(routeLoaders.notFound);
const DeployModel = lazyRoute(routeLoaders.deployModel);
const Deployments = lazyRoute(routeLoaders.deployments);
const SliceModels = lazyRoute(routeLoaders.sliceModels);
const TokenKeys = lazyRoute(routeLoaders.tokenKeys);
const ConnectionKeys = lazyRoute(routeLoaders.connectionKeys);
const Transfers = lazyRoute(routeLoaders.transfers);
const WholeModels = lazyRoute(routeLoaders.wholeModels);
const Documentation = lazyRoute(routeLoaders.documentation);
const Forbidden = lazyRoute(routeLoaders.forbidden);

/**
 * Route changes cross-fade upward by a few pixels — enough to read as a new
 * screen arriving, short enough that it never delays the operator.
 */
function Page({ children }: { children: React.ReactNode }) {
  return (
    <motion.div
      initial={{ opacity: 0, y: 8 }}
      animate={{ opacity: 1, y: 0 }}
      exit={{ opacity: 0, y: -6 }}
      transition={{ duration: 0.19, ease: [0.22, 1, 0.36, 1] }}
      className="h-full min-w-0"
    >
      {children}
    </motion.div>
  );
}

function RouteFallback({ fullScreen = false }: { fullScreen?: boolean }) {
  return (
    <div
      className={fullScreen ? "min-h-screen bg-ink" : "h-full min-h-[12rem] bg-ink"}
      aria-busy="true"
    />
  );
}

/**
 * The chat holds a live stream and a scroll position, so it renders outside the
 * page transition: unmounting it to animate would drop tokens mid-answer.
 */
/**
 * A screen of a feature still in development (`DEV_ONLY_ROUTES` in `components/nav.ts`):
 * outside development mode its address goes back to the Dashboard.
 */
function DevOnly({ children }: { children: React.ReactNode }) {
  const { data: node, isLoading } = useNode();
  if (isLoading) return null;
  return node?.pom_dev_mode === true ? <>{children}</> : <Navigate to="/" replace />;
}

/** `/transfers/send` from before Send file joined the Transfers screen. */
function TransfersSendRedirect() {
  const { search } = useLocation();
  return <Navigate to={`/transfers${search}`} replace />;
}

/**
 * What the current address opens and how it sits: the plugin route that claims
 * it, whether the profile may open it, and whether it owns the whole viewport.
 * Read by the shell and by `RouteContent`, which also runs inside a dock
 * window under that window's own router (`components/pieces/windows.tsx`).
 */
function useRouteFrame() {
  const location = useLocation();
  const { profile, known: profileKnown } = useProfile();
  const pluginUi = usePluginUi();
  // The Logs screen's own tabs (`/logs/console`, `/logs/source/...`) are the
  // POM's even while a plugin claims `/logs`: plugin routes match by prefix,
  // and the logs plugin's screen would take every tab's address.
  // `/logs` itself is the plugin's Request logs only for the profiles it
  // serves; a worker under an admin-only claim lands on the POM's tabs.
  const pluginRoute =
    isLogsHubPath(location.pathname) ||
    (location.pathname === "/logs" && hasLogsHub(profile) && !pluginServesLogs(profile))
      ? null
      : resolvePluginRoute(location.pathname);
  /*
   * The profile guard lives here, and not inside each route, because here it
   * is a single one: `/chat` renders outside `<Routes>` (see below), so a guard
   * per route would leave exactly that one out. Hiding the item in the menu is not
   * enough - the address is still typeable.
   *
   * The decision is made by `lib/access.ts`, the same table that filters the menu.
   */
  // Fails closed: until the node says which profile this is, no route opens.
  const allowed = profileKnown && canAccessRoute(location.pathname, profile);
  /*
   * Screens provided by plugins (`lib/pluginUi.ts`) use the namespace of the
   * plugin's own `plugin_code` inside the `/admin-ui` basename. A manifest may
   * claim `/logs` or `/statistics` to replace the corresponding native fallback
   * when there is no other plugin with the same claim.
   */
  const enterprisePath = isEnterprisePath(location.pathname);
  /*
   * `/logs` and `/statistics` are also POM's advertising fallbacks. Until the node
   * answers `GET /api/ui/plugins/ui` the registry cannot know whether a plugin
   * claims them, so the advertising card would flash in front of a plugin that is
   * about to take the screen: the pieces animation is drawn while that answer is
   * still on its way.
   */
  const pluginUiPending = pluginUi.isPending === true;
  const isChat = allowed && location.pathname === "/chat";
  const isEmbeddedChat = allowed && location.pathname === "/admin-ui/chat";
  // Screens that own the whole viewport and scroll inside themselves, instead
  // of sitting in the centred, padded column the other pages use.
  const isDashboard = location.pathname === "/";
  // Barred, the screen goes back to the centred column: the notice is a small card, and
  // the full-screen layout does not scroll internally.
  const isFullBleed =
    allowed &&
    (isDashboard ||
      location.pathname === "/documentation" ||
      location.pathname === "/deploy" ||
      location.pathname === "/deployments" ||
      pluginRoute?.route.full_bleed === true ||
      isLogsHubPath(location.pathname) ||
      location.pathname === "/pieces" ||
      location.pathname === "/public-networks" ||
      location.pathname === "/network-chat" ||
      location.pathname === "/config/keys/api" ||
      location.pathname === "/models" ||
      location.pathname === "/models/slice" ||
      location.pathname === "/plugins" ||
      location.pathname === "/transfers");
  return {
    location,
    profile,
    profileKnown,
    pluginRoute,
    allowed,
    enterprisePath,
    pluginUiPending,
    isChat,
    isEmbeddedChat,
    isFullBleed,
  };
}

/**
 * The screen the current address opens: the profile guard, a plugin screen,
 * the advertising fallbacks, the Chat or the native route table. The shell
 * draws it in `<main>`; a dock window draws it under its own router.
 */
function RouteContent() {
  const { location, profile, profileKnown, pluginRoute, allowed, enterprisePath, pluginUiPending, isChat, isFullBleed } =
    useRouteFrame();
  return (
    <ErrorBoundary resetKey={location.pathname}>
      <Suspense fallback={<RouteFallback />}>
        {!profileKnown ? (
          <RouteFallback />
        ) : !allowed && location.pathname === "/" ? (
          /*
           * The `/` is the Dashboard, which `infer` does not open. Sending it to the
           * refusal would make the interface open in a dead end: the profile's
           * home screen is what answers for it.
           */
          <Navigate to={homeRoute(profile)} replace />
        ) : !allowed ? (
          <div className="mx-auto w-full max-w-[1400px] px-4 py-6 sm:px-6 lg:px-8">
            <Page>
              <Forbidden />
            </Page>
          </div>
        ) : location.pathname === "/logs/statistics" ? (
          // Old alias, kept outside `<Routes>` because the
          // destination is also a plugin route or the Enterprise showcase.
          <Navigate to="/statistics" replace />
        ) : pluginRoute ? (
          <div className={pluginRoute.route.full_bleed ? "h-full w-full" : "mx-auto w-full max-w-[1400px] px-4 py-6 sm:px-6 lg:px-8"}>
            {location.pathname === "/logs" ? (
              <LogsTabs>
                <PluginScreen
                  key={`${pluginRoute.code}:${pluginRoute.route.path}`}
                  resolved={pluginRoute}
                />
              </LogsTabs>
            ) : (
              <PluginScreen
                key={`${pluginRoute.code}:${pluginRoute.route.path}`}
                resolved={pluginRoute}
              />
            )}
          </div>
        ) : enterprisePath ? (
          pluginUiPending ? (
            <PluginLoading />
          ) : location.pathname === "/logs" && hasLogsHub(profile) ? (
            // No plugin serves the request logs: the Logs entry opens the
            // POM's own tabs (cluster console, engines and services).
            <Navigate to={logsHome(profile)} replace />
          ) : (
            <EnterpriseFeatureShowcase kind={location.pathname.startsWith("/logs") ? "logs" : "statistics"} />
          )
        ) : isChat ? (
          <Chat />
        ) : (
          <div className={isFullBleed ? "h-full w-full" : "mx-auto w-full max-w-[1400px] px-4 py-6 sm:px-6 lg:px-8"}>
            <AnimatePresence mode="wait">
              <Routes location={location} key={location.pathname}>
                <Route path="/" element={<Page><Dashboard /></Page>} />
                <Route path="/public-networks" element={<Page><PublicNetworks /></Page>} />
                <Route path="/network-chat" element={<NetworkChatRedirect />} />
                <Route path="/models" element={<Page><WholeModels /></Page>} />
                {/* The search moved to the Hugging Face plugin; an old link lands on it, or on Models. */}
                <Route path="/models/remote" element={<Navigate to={modelSearchRoute() ?? "/models"} replace />} />
                <Route path="/models/slice" element={<Page><SliceModels /></Page>} />
                <Route path="/shards" element={<Navigate to="/models" replace />} />
                <Route path="/deploy" element={<Page><DeployTabs><DeployModel /></DeployTabs></Page>} />
                <Route path="/deploy/image" element={<Navigate to="/deploy?mode=image" replace />} />
                <Route path="/deployments" element={<Page><DeployTabs><Deployments /></DeployTabs></Page>} />
                <Route path="/logs/console" element={<Page><LogsTabs><LogsConsole /></LogsTabs></Page>} />
                <Route path="/logs/source/:code" element={<Page><LogsTabs><LogSource /></LogsTabs></Page>} />
                {/* The plugin's deployment logs joined the Cluster console tab. */}
                <Route path="/deployments/logs" element={<Navigate to={`/logs/console${location.search}`} replace />} />
                {/* Keep the former deploy URL working for old bookmarks. */}
                <Route path="/shards/deploy" element={<Navigate to="/deploy" replace />} />
                <Route path="/transfers" element={<Page><Transfers /></Page>} />
                {/* Sending a file is a panel of Transfers now; old links keep their `?filename=`. */}
                <Route path="/transfers/send" element={<TransfersSendRedirect />} />
                <Route path="/plugins" element={<Page><Plugins /></Page>} />
                <Route path="/documentation" element={<Page><Documentation /></Page>} />
                <Route path="/config/network" element={<Page>{isDemoUser() ? <DemoNetwork /> : <NetworkSettings />}</Page>} />
                <Route path="/config/network/participants" element={<Page><NetworkParticipants /></Page>} />
                <Route path="/config/my-machine" element={<Page><MyMachine /></Page>} />
                <Route path="/config/networks" element={<Page><JoinedNetworks /></Page>} />
                <Route path="/config/networks/:networkId" element={<Page><JoinedNetwork /></Page>} />
                <Route path="/config/credit" element={<Page><DevOnly><MyCredit /></DevOnly></Page>} />
                <Route path="/config/payments" element={<Page><DevOnly><Payments /></DevOnly></Page>} />
                <Route path="/config/usage" element={<Page><MyBudget /></Page>} />
                <Route path="/config/my-keys" element={<Page><MyKeys /></Page>} />
                <Route path="/config/providers" element={<Page><Providers /></Page>} />
                <Route path="/config/mcp-servers" element={<Page><McpServers /></Page>} />
                <Route path="/config/budget" element={<Navigate to="/config/usage" replace />} />
                <Route path="/config/administration" element={<Page><AdminAuthority /></Page>} />
                <Route path="/config/preferences" element={<Page><Preferences /></Page>} />
                <Route path="/config/preferences/admin" element={<Page><Preferences administrative /></Page>} />
                <Route path="/config/about" element={<Page><About /></Page>} />
                <Route path="/config/appearance" element={<Page><Appearance /></Page>} />
                <Route path="/pieces" element={<Page><Pieces /></Page>} />
                {/* Services became Pieces, a main menu entry. */}
                <Route path="/config/services" element={<Navigate to="/pieces" replace />} />
                <Route path="/config/background-services" element={<Navigate to="/pieces" replace />} />
                <Route path="/config/keys/api" element={<Page><TokenKeys /></Page>} />
                <Route path="/config/keys/connection" element={<Page><ConnectionKeys /></Page>} />
                <Route path="/config/folders" element={<Page><ModelPaths /></Page>} />
                <Route path="/config/storage" element={<Page><ModelPaths /></Page>} />
                <Route path="*" element={<Page><NotFound /></Page>} />
              </Routes>
            </AnimatePresence>
          </div>
        )}
      </Suspense>
    </ErrorBoundary>
  );
}

/** `RouteContent` in a box that scrolls like `<main>` does: a dock window's body. */
function RouteViewport() {
  const { isChat, isFullBleed } = useRouteFrame();
  return (
    <div className={isChat || isFullBleed ? "h-full min-h-0 overflow-hidden" : "h-full min-h-0 overflow-y-auto overflow-x-hidden overscroll-y-contain"}>
      <RouteContent />
    </div>
  );
}

/**
 * A dock window's screen drawn inline (`windows.tsx`, `INLINE_ROUTES`): the
 * same content an iframe window draws (`isWindowFrame` below), under a router
 * of its own so a link inside moves only this window. The page's router is
 * hidden from it (`UNSAFE_LocationContext` reset), since React Router refuses
 * a router inside another. Its box is a size container, so the screen's
 * breakpoints read the window (`lib/inlineWindow.tsx`).
 */
function InlineWindowScreen({ path, appKey }: { path: string; appKey: string }) {
  const root = useRef<HTMLDivElement>(null);
  return (
    <UNSAFE_LocationContext.Provider value={null as unknown as ContextType<typeof UNSAFE_LocationContext>}>
      <MemoryRouter initialEntries={[path]} future={{ v7_startTransition: true, v7_relativeSplatPath: true }}>
        <InlineWindowProvider appKey={appKey} root={root}>
          <ChatSessionProvider>
            <UnsavedChangesGuard windowKey={appKey}>
              <div ref={root} className="h-full min-h-0 w-full overflow-hidden" style={{ containerType: "inline-size" }}>
                <WindowLeadInset root={root} />
                <SettingsWindow>
                  <RouteViewport />
                </SettingsWindow>
              </div>
            </UnsavedChangesGuard>
          </ChatSessionProvider>
        </InlineWindowProvider>
      </MemoryRouter>
    </UNSAFE_LocationContext.Provider>
  );
}

/** The network Chat is a tab of Networks now; old links (the bell's `?lobby=`) keep working. */
function NetworkChatRedirect() {
  const { search } = useLocation();
  const params = new URLSearchParams(search);
  params.set("tab", "chat");
  return <Navigate to={`/public-networks?${params.toString()}`} replace />;
}

/** At or above this width the panel is a desktop: no Sidebar, Pieces as home. */
const DESKTOP_QUERY = "(min-width: 1024px)";

/**
 * On a desktop the POM opens on Pieces, the desktop the dock and the windows
 * belong to: a visit that lands on `/` goes there, once, when this profile
 * may see it. On a phone the Dashboard stays the home, with the Sidebar.
 */
function DesktopHome() {
  const { profile, known } = useProfile();
  const { pathname } = useLocation();
  const navigate = useNavigate();
  const done = useRef(false);
  useEffect(() => {
    if (done.current || !known) return;
    done.current = true;
    const desktop = typeof window.matchMedia === "function" && window.matchMedia(DESKTOP_QUERY).matches;
    if (desktop && pathname === "/" && canAccessRoute("/pieces", profile)) navigate("/pieces", { replace: true });
  }, [known, pathname, profile, navigate]);
  return null;
}

export default function App() {
  const { t, locale } = useI18n();
  const { profile } = useProfile();
  const pluginUi = usePluginUi();
  // The registry is read by `canAccessRoute` and by the menu; it must be up to date
  // before any child consults the guard.
  setPluginUi(pluginUi.data?.plugins);
  // Each plugin brings its own texts; follows active plugins and language.
  const activePlugins = pluginUiSnapshot();
  useEffect(() => {
    void syncPluginCatalogs(activePlugins ?? [], locale);
  }, [activePlugins, locale]);
  const { location, isChat, isFullBleed, isEmbeddedChat } = useRouteFrame();
  const adminSurface = useAdminSurface();
  const [adminReady, setAdminReady] = useState(false);
  // Every machine's last name, so one that left is not shown as its id.
  useNodeNames(adminSurface.data === "available" || adminReady);
  // A machine on its first run names itself and its network before the panel
  // opens. Asked only past the gate, where the guide route answers.
  const wizard = useFirstRunWizard(
    profile === "admin" &&
      !isEmbeddedChat &&
      !isWindowFrame() &&
      (adminSurface.data === "available" || (adminSurface.data === "requires-password" && adminReady)),
  );

  /*
   * The administrative session may die with the tab open: it lives in the node's
   * memory, and a restart or the 8 h validity takes it away. Who redoes the probe is
   * `useAdminSurface` itself; here we only forget that this tab already went
   * through the gate, otherwise the "requires-password" answer would stay hidden
   * behind an `adminReady` left over from a session that no longer exists.
   */
  useEffect(() => onAdminSessionLost(() => setAdminReady(false)), []);
  const [sessionKnown, setSessionKnown] = useState(false);
  const pastGate =
    adminSurface.data === "available" || (adminSurface.data === "requires-password" && adminReady);
  // An admin's change to what this machine may see lands at once.
  useViewRevisionRefresh(pastGate);
  useEffect(() => {
    if (!pastGate) return;
    let live = true;
    void loadSession().then(() => live && setSessionKnown(true));
    return () => {
      live = false;
    };
  }, [pastGate]);

  // A demonstration visit: a seat, or a place in the queue.
  const demoSeat = useDemoSeat(sessionKnown && isDemoUser());
  const demoQueued = sessionKnown && isDemoUser() && demoSeat?.state === "queued";
  // The queue reaches nothing else: once the seat comes, load the panel fresh.
  const wasQueued = useRef(false);
  useEffect(() => {
    if (wasQueued.current && !demoQueued) window.location.reload();
    wasQueued.current = demoQueued;
  }, [demoQueued]);

  // A demonstration visit opens on Pieces (with the Chat in a window,
  // `DemoChatWindow`), not on the Dashboard: the sign-in lands on `/`, and
  // only that first landing is moved.
  const navigate = useNavigate();
  useEffect(() => {
    if (!sessionKnown || !isDemoUser() || demoSeat?.state !== "active") return;
    let landed = false;
    try {
      landed = window.sessionStorage.getItem("pom.demo.landed") === "1";
      window.sessionStorage.setItem("pom.demo.landed", "1");
    } catch {
      /* without storage, every visit to `/` stays where it is after the first */
    }
    if (!landed && location.pathname === "/") navigate("/pieces", { replace: true });
    // Only when the seat is first known.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [sessionKnown, demoSeat?.state]);

  // Undefined means the probe has not answered yet. Rendering either branch on
  // a guess flashes the wrong screen, so hold the paint for one request.
  if (adminSurface.isLoading) return <div className="h-full bg-ink" />;
  if (adminSurface.isError || !adminSurface.data) return <AdminAccessUnavailable />;
  if (adminSurface.data === "local-only") return <AdminLocalOnly />;
  if (adminSurface.data === "requires-password" && !adminReady) {
    return <AdminAccessGate onAuthenticated={() => setAdminReady(true)} />;
  }
  // Past the gate: who this session is decides what the menu offers.
  if (!sessionKnown) return <div className="h-full bg-ink" />;
  if (demoQueued && demoSeat) return <DemoQueue seat={demoSeat} />;

  /*
   * The native macOS status bar panel loads this route inside a narrow
   * `WKWebView`. It renders the same Chat without Sidebar or Topbar,
   * because the administrative chrome does not fit the width of a phone.
   *
   * It deliberately sits **after** the access gate above: the panel uses the
   * same `HttpOnly` cookie session as the browser, and not a credential path
   * of its own.
   */
  if (isEmbeddedChat) {
    return (
      <ErrorBoundary>
        <Suspense fallback={<RouteFallback fullScreen />}>
          <div className="h-full min-h-0 w-full overflow-hidden bg-ink">
            <Chat />
          </div>
        </Suspense>
      </ErrorBoundary>
    );
  }

  /*
   * The content of a dock window (`components/pieces/windows.tsx`): the screen
   * alone, in an iframe the size of the window, so its breakpoints follow the
   * window. Past the same gate and session as the shell.
   */
  if (isWindowFrame()) {
    return (
      <ChatSessionProvider>
        <UnsavedChangesGuard>
          <div className="h-full min-h-0 w-full overflow-hidden">
            <PluginContextBridge />
            <WindowLeadInset />
            <SettingsWindow>
              <RouteViewport />
            </SettingsWindow>
          </div>
        </UnsavedChangesGuard>
      </ChatSessionProvider>
    );
  }

  if (wizard.loading) return <div className="h-full bg-ink" />;
  if (wizard.step) {
    return (
      <ErrorBoundary>
        <FirstRunWizard step={wizard.step} />
      </ErrorBoundary>
    );
  }
  // The password screen replaces the shell, like the wizard, on every profile.
  if (location.pathname === "/config/password") {
    return (
      <ErrorBoundary>
        <ChangePassword />
      </ErrorBoundary>
    );
  }

  // The POM's "operating system" (Pieces and the dock over every screen) is the
  // operator's, and a demo visitor's too, read-only: not a person signed in
  // through a provider on a node that is not a demonstration.
  const piecesEnabled = !isUserSession() || isDemoUser();
  const shell = (
      <div className="flex h-full min-h-0 w-full overflow-hidden">
        {/*
          The chrome gets its own boundaries. The routed page below is the part
          that is expected to fail, but a toolbar that throws used to blank the
          whole window - including the menu that gets the operator out of it.
        */}
        <ErrorBoundary fallback={null}>
          <PluginBridge />
        </ErrorBoundary>
        <ErrorBoundary fallback={null}>
          <ShellOverlay />
        </ErrorBoundary>
        {isDemoUser() && (
          <ErrorBoundary fallback={null}>
            <DemoWelcome seat={demoSeat} />
          </ErrorBoundary>
        )}
        <ErrorBoundary fallback={null}>
          <Sidebar />
        </ErrorBoundary>
        <ErrorBoundary fallback={null}>
          <FirstRunGuide enabled={profile === "admin"} />
        </ErrorBoundary>
        <div className="relative flex min-w-0 flex-1 flex-col">
          <ErrorBoundary
            fallback={
              <div className="border-b border-line px-4 py-3 text-xs text-faint">
                {t("app.topbarFailed")}
              </div>
            }
          >
            <DesktopHome />
            <Topbar />
          </ErrorBoundary>
          {/* The windows open over the screen, below the top bar: a layer over
              the whole column put their title bars under it. */}
          <div className="relative isolate flex min-h-0 flex-1 flex-col">
          {/* The wallpaper behind every screen, as behind the windows: Pieces
              draws its own, the others are tinted over this one. */}
          {piecesEnabled && location.pathname !== "/pieces" && <ShellWallpaper />}
          {/* In full screen mode, Settings and a plugin with several pages list
              them on the side, as in their windows. */}
          <SettingsWindow>
          {/* Pieces runs under the translucent top bar, so the wallpaper shows
              through it; every other screen starts below the bar. */}
          <main
            className={clsx(
              "relative",
              isChat || isFullBleed ? "min-h-0 flex-1 overflow-hidden" : "min-h-0 flex-1 overflow-y-auto overflow-x-hidden overscroll-y-contain",
              location.pathname !== "/pieces" && "pt-8",
              // A screen over the wallpaper: the Chat lets more of it through.
              piecesEnabled && location.pathname !== "/pieces" && (SEE_THROUGH.has(location.pathname) ? "bg-ink/80" : "bg-ink/90"),
            )}
          >
            <RouteContent />
          </main>
          </SettingsWindow>
          {piecesEnabled && (
            <ErrorBoundary fallback={null}>
              <WindowLayer renderInline={InlineWindowScreen} />
            </ErrorBoundary>
          )}
          {piecesEnabled && isDemoUser() && (
            <ErrorBoundary fallback={null}>
              <DemoChatWindow />
            </ErrorBoundary>
          )}
          </div>
          {/* Over the content column, so it centres on the screens and not
              on the window with the menu beside them. */}
          {piecesEnabled && (
            <ErrorBoundary fallback={null}>
              <Dock />
            </ErrorBoundary>
          )}
        </div>
      </div>
  );
  return (
    <ChatSessionProvider>
      <UnsavedChangesGuard>
        {piecesEnabled ? (
          <WindowsProvider>
            <PiecesProvider>{shell}</PiecesProvider>
          </WindowsProvider>
        ) : (
          shell
        )}
      </UnsavedChangesGuard>
    </ChatSessionProvider>
  );
}
