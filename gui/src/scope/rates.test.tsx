// @vitest-environment jsdom
import { fireEvent, render, within } from "@testing-library/react";
import { expect, test, vi } from "vitest";
import { Inspector } from "./Inspector";
import { Footer, Toolbar } from "./Toolbar";
import { initialize, useSession } from "./state";
import type { Status } from "../backend/session";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke, isTauri: () => true }));

test("the live request and the shown device frame can differ", async () => {
  const status = {
    basis: "9:1:2",
    pending: false,
    ai: "0",
    player: null,
    rate: 1e6,
    held: true,
    previous: true,
    rates: [1e6, 4e6, 8e6, 16e6, 48e6],
    length: 16384,
    frame: {
      rate: 48e6,
      unknown: true,
      continuity: "Unknown",
      length: 16384,
      raw: [false, false],
      trigger: { mode: 0, source: 1, level: 0.5, falling: false },
    },
  } as unknown as Status;
  invoke.mockResolvedValue({
    source: "Device",
    owner: true,
    recording: false,
    offline: false,
    generation: 1,
    player: false,
    trigger: null,
    first: false,
    shutdownError: null,
  });
  const ui = render(
    <>
      <Inspector />
      <Toolbar expanded={false} toggle={() => {}} />
      <Footer />
    </>,
  );
  const select = ui.container.querySelector<HTMLSelectElement>("#rate")!;
  expect(select.disabled).toBe(true);
  ui.unmount();
  await initialize();
  for (const variant of [
    { pending: true },
    { ai: "3" },
    { player: { name: "clip", index: 1, total: 1 } },
    { rates: [1e6] },
    {},
  ]) {
    useSession.setState({
      status: { ...status, ...variant },
      source: "Device",
      connected: true,
    });
    const next = render(
      <>
        <Inspector />
        <Toolbar expanded={false} toggle={() => {}} />
        <Footer />
      </>,
    );
    const rate = next.container.querySelector<HTMLSelectElement>("#rate")!;
    expect(rate.disabled).toBe(!!Object.keys(variant).length);
    if (!rate.disabled) {
      expect(Array.from(rate.options, (o) => +o.value)).toEqual(status.rates);
      expect(next.container.querySelector("footer")?.textContent).toContain(
        "48 MSa/s: possible block gaps",
      );
      fireEvent.change(rate, { target: { value: "8000000" } });
      expect(invoke).toHaveBeenCalledWith(
        "action",
        expect.objectContaining({
          action: { op: "rate", basis: status.basis, rate: 8e6 },
        }),
      );
      expect(within(next.container).getByText("Reset")).toBeTruthy();
    }
    next.unmount();
  }
});
