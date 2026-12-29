import { useRef } from "react";
import { open, send, useSession } from "./state";

export function Library() {
  const dialog = useRef<HTMLDialogElement>(null),
    { status, source } = useSession();
  return (
    <>
      <button id="library" onClick={() => dialog.current?.showModal()}>
        Recordings
      </button>
      <dialog ref={dialog} aria-label="Recordings">
        <div className="row">
          <strong>Recordings</strong>
          <button onClick={() => dialog.current?.close()}>Close</button>
        </div>
        <p>Documents / ISDS Next</p>
        <div id="clips" className="stack">
          <button
            className="box"
            disabled={status?.recording}
            onClick={() => {
              dialog.current?.close();
              void open();
            }}
          >
            Open .isds file
          </button>
          {status?.saved.map((file) => (
            <button
              key={file.id}
              className="box"
              disabled={status.recording}
              onClick={() => {
                dialog.current?.close();
                void send({ op: "saved", id: file.id });
              }}
            >
              View {file.id} · {file.frames} frames · {file.seconds.toFixed(1)}{" "}
              s
            </button>
          ))}
          {source && (
            <button
              onClick={() => {
                if (
                  confirm("Disconnect? An owned session will end for everyone.")
                ) {
                  dialog.current?.close();
                  void send({ op: "disconnect" });
                }
              }}
            >
              Disconnect
            </button>
          )}
        </div>
      </dialog>
    </>
  );
}
export function Record() {
  const state = useSession((x) => x.status);
  return (
    <button
      id="record"
      className="box"
      disabled={!state || !!state.player}
      onClick={() => send({ op: "record" })}
    >
      {state?.recording ? (
        "■ Stop"
      ) : (
        <>
          <span style={{ color: "#e95f49" }}>●</span> Record
        </>
      )}
    </button>
  );
}
export function Transport() {
  const { status, source } = useSession(),
    player = status?.player;
  if (!player) return null;
  const seek = (number: number) => send({ op: "seek", number });
  return (
    <div className="transport">
      <span>{player.name}</span>
      <button
        aria-label="Previous frame"
        onClick={() => seek(Math.max(1, player.index - 1))}
      >
        −
      </button>
      <input
        aria-label="Frame"
        type="range"
        min={1}
        max={player.total || 1}
        value={player.index}
        onChange={(e) => seek(+e.target.value)}
      />
      <output>
        {player.index}/{player.total}
      </output>
      <button aria-label="Next frame" onClick={() => seek(player.index + 1)}>
        +
      </button>
      <button onClick={() => send({ op: source ? "live" : "disconnect" })}>
        {source ? "Live" : "Close file"}
      </button>
    </div>
  );
}
