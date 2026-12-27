import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { BrowserRouter } from "react-router-dom";
import App from "./App";
import "./index.css";
import { ProfileProvider } from "./lib/profile";
import { ThemeProvider } from "./lib/theme";
import { ToastProvider } from "./lib/toast";
import { LocaleProvider } from "./i18n/provider";
import { applyBranding, cachedBranding, onBrandingChange, refreshBranding } from "./lib/brand";

const queryClient = new QueryClient({
  defaultOptions: {
    queries: {
      // A node that is mid-restart answers with a connection error; retrying
      // once absorbs that without pretending the cluster is down.
      retry: 1,
      refetchOnWindowFocus: true,
      staleTime: 1000,
    },
  },
});

const BASENAME = "/admin-ui";

/*
 * The node answers any unknown GET with this page, but the router only
 * renders under its basename: opened at `/setup`, it drew nothing at all. Move
 * such an address under the basename instead of leaving a blank screen.
 */
const { pathname, search, hash } = window.location;
if (pathname !== BASENAME && !pathname.startsWith(`${BASENAME}/`)) {
  window.location.replace(`${BASENAME}${pathname}${search}${hash}`);
}

/*
 * The document never scrolls (`index.css`): the panes do. A focus that reaches
 * for an element out of view scrolls it anyway, `overflow: hidden` or not, and
 * a dock window was left showing only the wallpaper with no way back. Put it back.
 */
window.addEventListener("scroll", () => {
  if (window.scrollX !== 0 || window.scrollY !== 0) window.scrollTo(0, 0);
});

/*
 * The operator's branding (Business Pack, `lib/brand.ts`) is applied before the
 * first render: from this browser's last copy at once, else after the node
 * answers (bounded wait). A branding that changed since redraws the app.
 */
const root = createRoot(document.getElementById("root")!);
let generation = 0;

function render() {
  root.render(
    <StrictMode key={generation}>
      <QueryClientProvider client={queryClient}>
        <LocaleProvider>
          <ProfileProvider>
            <ThemeProvider>
              <ToastProvider>
                {/* Opt in to the v7 behaviour now: it is what this app already
                    assumes, and it keeps the dev console free of deprecation
                    noise so a real warning stands out. */}
                <BrowserRouter
                  basename={BASENAME}
                  future={{ v7_startTransition: true, v7_relativeSplatPath: true }}
                >
                  <App />
                </BrowserRouter>
              </ToastProvider>
            </ThemeProvider>
          </ProfileProvider>
        </LocaleProvider>
      </QueryClientProvider>
    </StrictMode>,
  );
}

onBrandingChange(() => {
  generation += 1;
  render();
});

const cached = cachedBranding();
if (cached) {
  applyBranding(cached);
  render();
  void refreshBranding().then((changed) => {
    if (changed) {
      generation += 1;
      render();
    }
  });
} else {
  void refreshBranding().finally(render);
}
