import { createRoot } from "react-dom/client";
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { Settings } from "./settings/Settings";
import { apply, useDesign } from "./settings/preferences";
import {
  edit,
  open,
  retry,
  recover,
  send,
  initialize,
  useSession,
  useView,
  volts,
} from "./scope/state";
import { Library, Record, Transport } from "./scope/Library";
import { Canvas, Readings } from "./scope/Display";
import { Inspector } from "./scope/Inspector";
import { Toolbar, Footer, pause } from "./scope/Toolbar";
import "./styles/base.css";
import "./styles/instrument.css";
import "./styles/cyberpunk.css";
import "./styles/space-age.css";
import "./styles/page.css";

function App() {
  const { look, profiles } = useDesign();
  const [settings, show] = useState(false),
    [measure, tab] = useState(false);
  const { error, source, status, connected, busy, offline, owner, recording } =
    useSession();
  const s = useView();
  const [panel, setPanel] = useState(!matchMedia("(max-width:920px)").matches);
  const [saved, expand] = useState<boolean | null>(null);
  const gear = useRef<HTMLButtonElement>(null),
    back = useRef<HTMLButtonElement>(null);
  useLayoutEffect(() => apply(look, profiles[look]), [look, profiles]);
  useLayoutEffect(() => {
    document.body.classList.toggle("wide", !settings && !panel);
  }, [panel, settings]);
  useEffect(() => {
    void initialize();
    const narrow = matchMedia("(max-width:920px)");
    const resize = () => setPanel(!narrow.matches);
    narrow.addEventListener("change", resize);
    return () => narrow.removeEventListener("change", resize);
  }, []);
  useEffect(() => {
    if (settings) back.current?.focus();
    const key = (e: KeyboardEvent) => {
      if (document.querySelector("dialog[open]")) return;
      if (e.key === "Escape" && settings) {
        show(false);
        gear.current?.focus();
      }
      if (
        (e.target instanceof Element &&
          e.target.matches("input,select,button,summary,[role=slider]")) ||
        e.metaKey ||
        e.ctrlKey ||
        e.altKey
      )
        return;
      if (e.key === "d") show(!settings);
      if (settings) return;
      const view = useView.getState();
      if (e.key === "c") edit({ cursor: !view.cursor });
      if (e.key === "m") edit({ overlay: !view.overlay });
      if (e.key === " ") {
        e.preventDefault();
        pause();
      }
    };
    document.addEventListener("keydown", key);
    return () => document.removeEventListener("keydown", key);
  }, [settings]);
  return (
    <>
      <header>
        <strong>
          <svg
            width="36"
            height="24"
            viewBox="0 0 36 24"
            fill="none"
            stroke="currentColor"
            strokeWidth="2.5"
          >
            <path d="M0 13H7L12 3L19 21L25 7L29 13H36" />
          </svg>
          ISDS NEXT
        </strong>
        {settings ? (
          <>
            <button
              ref={back}
              onClick={() => {
                show(false);
                gear.current?.focus();
              }}
            >
              Back
            </button>
            <b>Settings</b>
          </>
        ) : (
          <nav>
            <button
              aria-pressed={!s.spectrum}
              onClick={() => edit({ spectrum: false })}
            >
              Scope
            </button>
            <button
              aria-pressed={s.spectrum}
              onClick={() => edit({ spectrum: true })}
            >
              Spectrum
            </button>
            <Library />
          </nav>
        )}
        <button
          className="push device"
          title="Disconnect"
          disabled={!source || busy}
          onClick={() => void send({ op: "disconnect" })}
        >
          {source}
          {source && (owner ? " / Host" : " / Attached")}
        </button>
        <button
          id="panel"
          hidden={settings}
          aria-label="Panel"
          aria-pressed={panel}
          onClick={() => setPanel(!panel)}
        >
          ◫ &nbsp;Panel
        </button>
        <button
          id="gear"
          ref={gear}
          aria-label="Settings"
          aria-pressed={settings}
          onClick={() => show(!settings)}
        >
          <svg
            width="20"
            height="20"
            viewBox="0 0 24 24"
            fill="none"
            stroke="currentColor"
            strokeWidth="1.8"
            aria-hidden="true"
          >
            <circle cx="12" cy="12" r="3" />
            <path d="M10 2h4l.7 2.6 2 .9 2.4-1.3 2.4 3.5-1.8 2 .3 2.3 2 1.8-1.4 4-2.7-.1-1.7 1.4-.4 2.8H9l-.8-2.8-1.9-1.4-2.9.1-1.4-4L4 12l.3-2.3-1.8-2 2.4-3.5 2.4 1.3 2-.9z" />
          </svg>
        </button>
      </header>
      {!settings && (
        <Toolbar
          record={<Record />}
          expanded={saved !== null}
          toggle={() => {
            if (saved === null) {
              expand(panel);
              setPanel(false);
            } else {
              setPanel(saved);
              expand(null);
            }
          }}
        />
      )}
      <main className={settings ? "settings" : ""}>
        <article>
          <div id="display">
            <Canvas />
            {!settings && !connected && (
              <div className="empty" role="alert">
                {error ||
                  (busy
                    ? "Connecting…"
                    : offline
                      ? "Offline file mode"
                      : "Disconnected")}
                <div>
                  {source && (
                    <button disabled={busy} onClick={recover}>
                      Restore {owner ? "host" : "attachment"}
                      {recording ? " · Recording" : ""}
                    </button>
                  )}
                  {!offline && (
                    <>
                      {" "}
                      <button disabled={busy} onClick={() => retry()}>
                        Reconnect
                      </button>
                      <button disabled={busy} onClick={() => retry(true)}>
                        Simulator
                      </button>
                    </>
                  )}
                  <button
                    disabled={busy}
                    onClick={async () => {
                      if (!source || (await send({ op: "disconnect" })))
                        await open();
                    }}
                  >
                    Open .isds file
                  </button>
                </div>
              </div>
            )}
          </div>
          <Transport />
          {status?.failure && (
            <span className="notice" role="alert">
              {status.failure}
            </span>
          )}
          {s.spectrum &&
            status?.frame?.spectrum &&
            status.frame.spectra.some((ok, i) => !ok && s.enabled[i]) && (
              <span className="notice">
                Spectrum unavailable:{" "}
                {status.frame.spectra
                  .flatMap((ok, i) =>
                    !ok && s.enabled[i] ? [`CH${i + 1}`] : [],
                  )
                  .join(", ")}
              </span>
            )}
          {connected && error && (
            <button
              className="notice"
              onClick={() => useSession.setState({ error: "" })}
            >
              {error} ×
            </button>
          )}
          {connected && (
            <Readings expanded={saved !== null} preview={settings && measure} />
          )}
        </article>
        {settings ? (
          <Settings
            measure={measure}
            onTab={tab}
            scale={volts[s.scale[0]]}
            fraction={s.scale[0] / (volts.length - 1)}
          />
        ) : (
          <Inspector />
        )}
      </main>
      <Footer />
    </>
  );
}
createRoot(document.getElementById("root")!).render(<App />);
