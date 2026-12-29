import { createRoot } from "react-dom/client";
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { Settings } from "./settings/Settings";
import { apply, useDesign } from "./settings/preferences";
import { connect, message } from "./backend/session";
import "./styles/base.css";
import "./styles/instrument.css";
import "./styles/cyberpunk.css";
import "./styles/space-age.css";
import "./styles/page.css";

function App() {
  const { look, profiles } = useDesign();
  const [settings, show] = useState(false),
    [measure, tab] = useState(false);
  const [error, report] = useState(""),
    [source, setSource] = useState("");
  const gear = useRef<HTMLButtonElement>(null),
    back = useRef<HTMLButtonElement>(null);
  useLayoutEffect(() => apply(look, profiles[look]), [look, profiles]);
  async function start(sim = false) {
    report("");
    try {
      await connect(sim);
      setSource(sim ? "Simulated" : "Device");
    } catch (e) {
      report(message(e));
    }
  }
  useEffect(() => {
    void start();
  }, []);
  useEffect(() => {
    if (settings) back.current?.focus();
    const key = (e: KeyboardEvent) => {
      if (e.key === "Escape" && settings) {
        show(false);
        gear.current?.focus();
      }
      if (
        e.key === "d" &&
        !(e.target as Element).matches("input,select,button,[role=slider]")
      )
        show(!settings);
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
            <button aria-pressed>Scope</button>
          </nav>
        )}
        <span className="push device">{source}</span>
        <button id="panel" hidden={settings}>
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
      <div className="tools" hidden={settings} />
      <main className={settings ? "settings" : ""}>
        <article>
          <div id="display">
            {!settings && error && (
              <div className="empty" role="alert">
                {error}
                <div>
                  <button onClick={() => start()}>Reconnect</button>
                  <button onClick={() => start(true)}>Simulator</button>
                </div>
              </div>
            )}
          </div>
        </article>
        {settings && <Settings measure={measure} onTab={tab} scale={1} />}
      </main>
      <footer>{source || "Disconnected"}</footer>
    </>
  );
}
createRoot(document.getElementById("root")!).render(<App />);
