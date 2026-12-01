import { test, expect } from "@playwright/test";
import { execFileSync, spawn, type ChildProcess } from "child_process";
import * as fs from "fs";
import * as path from "path";

const PORT = 8097;
const BASE_URL = `http://127.0.0.1:${PORT}`;
const SESSION_ID = "e2ecollab01";
const WS_URL = `ws://127.0.0.1:${PORT}/ws/session/${SESSION_ID}`;

interface WsServerEvent {
  type: string;
  session?: {
    session_hash: string;
    revision: number;
    source: string;
    peers: Array<{ peer_id: string; display_name: string }>;
  };
  peers?: Array<{ peer_id: string; display_name: string }>;
  revision?: number;
  source?: string;
  author_peer_id?: string;
  frame?: {
    peer_id: string;
    selected_track_id?: string;
    active_knob_drag?: {
      track_id: string;
      param_id: string;
      normalized_value: number;
      formatted_value: string;
    };
  };
  thread?: {
    id: string;
    line?: number;
    element_kind?: string;
    element_id?: string;
    messages: Array<{ id: string; content_markdown: string }>;
  };
  message?: {
    id: string;
    text: string;
    referenced_line?: number;
    referenced_track_id?: string;
  };
}

declare global {
  interface Window {
    __tonaCollabWs?: WebSocket;
    __tonaCollabEvents?: WsServerEvent[];
    __tonaCollabFiveReceivedAtMs?: number;
  }
}

let serverProcess: ChildProcess | null = null;
let tempStorageDir = "";

async function waitForHealth(url: string, timeoutMs = 15_000): Promise<void> {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    try {
      const res = await fetch(`${url}/api/health`);
      if (res.ok) {
        return;
      }
    } catch (err) {
      console.warn("waitForHealth retry:", err);
    }
    await new Promise((r) => setTimeout(r, 150));
  }
  throw new Error(
    `tona-server at ${url} did not become healthy within ${timeoutMs}ms`,
  );
}

async function ensureTonaServer(): Promise<void> {
  try {
    const res = await fetch(`${BASE_URL}/api/health`);
    if (res.ok) {
      return;
    }
  } catch (err) {
    console.warn("Starting tona-server:", err);
  }

  const repoRoot = path.resolve(__dirname, "..");
  const targetDir =
    process.env.CARGO_TARGET_DIR ?? path.join(repoRoot, "target");
  const releaseBinPath = path.join(targetDir, "release", "tona-server");
  const debugBinPath = path.join(targetDir, "debug", "tona-server");
  const binPath = fs.existsSync(releaseBinPath) ? releaseBinPath : debugBinPath;
  if (!fs.existsSync(binPath)) {
    execFileSync(
      "cargo",
      [
        "build",
        "-j",
        "2",
        "-p",
        "tonalang",
        "--features",
        "server",
        "--bin",
        "tona-server",
      ],
      {
        cwd: repoRoot,
        env: { ...process.env, CARGO_TARGET_DIR: targetDir },
        stdio: "inherit",
      },
    );
  }

  tempStorageDir = path.join(targetDir, `tona_e2e_collab_${Date.now()}`);
  fs.mkdirSync(tempStorageDir, { recursive: true });

  const buildWebDir = path.join(repoRoot, "tona", "build", "web");
  const staticDir = fs.existsSync(buildWebDir)
    ? buildWebDir
    : path.join(repoRoot, "tona", "web");

  serverProcess = spawn(
    binPath,
    [
      "--host",
      "127.0.0.1",
      "--port",
      String(PORT),
      "--storage-dir",
      tempStorageDir,
      "--static-dir",
      staticDir,
    ],
    {
      cwd: repoRoot,
      stdio: "ignore",
      detached: true,
    },
  );

  await waitForHealth(BASE_URL);
}

test.describe("M8.11 — Real Multi-Client Two-Browser WebSocket Collaboration E2E", () => {
  test.beforeAll(async () => {
    await ensureTonaServer();
  });

  test.afterAll(async () => {
    if (serverProcess?.pid) {
      try {
        process.kill(-serverProcess.pid, "SIGTERM");
      } catch (err) {
        console.warn("Server already exited:", err);
      }
      serverProcess = null;
    }
    if (tempStorageDir && fs.existsSync(tempStorageDir)) {
      fs.rmSync(tempStorageDir, { recursive: true, force: true });
    }
  });

  test("Two isolated browser contexts join #s=e2ecollab01 and exchange surgical_edit, 30 Hz presence_frame, inline .tona-line-mapped comments, line rebasing, and peer chat in < 500 ms", async ({
    browser,
  }) => {
    const contextA = await browser.newContext();
    const contextB = await browser.newContext();
    const pageA = await contextA.newPage();
    const pageB = await contextB.newPage();

    try {
      const respA = await pageA.goto(`${BASE_URL}/#s=local`, {
        waitUntil: "networkidle",
      });
      const respB = await pageB.goto(`${BASE_URL}/#s=local`, {
        waitUntil: "networkidle",
      });
      expect(respA?.status()).toBe(200);
      expect(respB?.status()).toBe(200);

      // Let initial Flutter/WASM studio boot settle on both pages so background WASM compilation
      // does not contend with the < 500 ms WebSocket broadcast measurement below.
      for (const p of [pageA, pageB]) {
        await p.waitForFunction(
          () => {
            const loader = document.getElementById("tona-studio-loader");
            const loaderHidden =
              !loader ||
              loader.classList.contains("tona-loader-hide") ||
              getComputedStyle(loader).opacity === "0";
            const win = window as unknown as {
              TonbandBridge?: { getLoopState?: () => string };
            };
            const bridge = win.TonbandBridge;
            if (!loaderHidden || typeof bridge?.getLoopState !== "function")
              return false;
            try {
              const ls = JSON.parse(String(bridge.getLoopState())) as {
                hasScriptEvents?: boolean;
              };
              return Boolean(ls.hasScriptEvents);
            } catch {
              return false;
            }
          },
          undefined,
          { timeout: 30_000 },
        );
      }
      await pageA.waitForTimeout(500);

      // Connect real browser WebSockets on pageA (peer_alice) and pageB (peer_bob) on single PORT
      await pageA.evaluate(async (wsUrl: string) => {
        window.__tonaCollabEvents = [];
        await new Promise<void>((resolve, reject) => {
          const ws = new WebSocket(wsUrl);
          window.__tonaCollabWs = ws;
          ws.onmessage = (ev) => {
            const events = window.__tonaCollabEvents ?? [];
            events.push(JSON.parse(String(ev.data)) as WsServerEvent);
            window.__tonaCollabEvents = events;
            if (window.__tonaCollabFiveReceivedAtMs === undefined) {
              const hasEdit = events.some((e) => e.type === "edit_applied");
              const hasPresence = events.some(
                (e) => e.type === "presence_frame_broadcast",
              );
              const commentUpdates = events.filter(
                (e) => e.type === "comment_thread_updated",
              );
              const hasChat = events.some(
                (e) => e.type === "chat_message_broadcast",
              );
              if (
                hasEdit &&
                hasPresence &&
                commentUpdates.length >= 2 &&
                hasChat
              ) {
                window.__tonaCollabFiveReceivedAtMs = Date.now();
              }
            }
          };
          ws.onopen = () => {
            ws.send(
              JSON.stringify({
                type: "join",
                peer_id: "peer_alice",
                display_name: "@alice",
                color_hex: "#EC4899",
              }),
            );
            resolve();
          };
          ws.onerror = () =>
            reject(new Error("WebSocket connection error on pageA"));
        });
      }, WS_URL);

      await pageB.evaluate(async (wsUrl: string) => {
        window.__tonaCollabEvents = [];
        await new Promise<void>((resolve, reject) => {
          const ws = new WebSocket(wsUrl);
          window.__tonaCollabWs = ws;
          ws.onmessage = (ev) => {
            const events = window.__tonaCollabEvents ?? [];
            events.push(JSON.parse(String(ev.data)) as WsServerEvent);
            window.__tonaCollabEvents = events;
            if (window.__tonaCollabFiveReceivedAtMs === undefined) {
              const hasEdit = events.some((e) => e.type === "edit_applied");
              const hasPresence = events.some(
                (e) => e.type === "presence_frame_broadcast",
              );
              const commentUpdates = events.filter(
                (e) => e.type === "comment_thread_updated",
              );
              const hasChat = events.some(
                (e) => e.type === "chat_message_broadcast",
              );
              if (
                hasEdit &&
                hasPresence &&
                commentUpdates.length >= 2 &&
                hasChat
              ) {
                window.__tonaCollabFiveReceivedAtMs = Date.now();
              }
            }
          };
          ws.onopen = () => {
            ws.send(
              JSON.stringify({
                type: "join",
                peer_id: "peer_bob",
                display_name: "@bob",
                color_hex: "#38BDF8",
              }),
            );
            resolve();
          };
          ws.onerror = () =>
            reject(new Error("WebSocket connection error on pageB"));
        });
      }, WS_URL);

      // 1. Wait for both pageA and pageB to receive 2 connected peers (peer_alice, peer_bob)
      const waitForTwoPeers = async (targetPage: typeof pageA) =>
        targetPage.evaluate(async () => {
          const deadline = performance.now() + 2_000;
          while (performance.now() < deadline) {
            const events = window.__tonaCollabEvents ?? [];
            for (const ev of events) {
              const peerList = ev.peers ?? ev.session?.peers ?? [];
              const ids = new Set(peerList.map((p) => p.peer_id));
              if (ids.has("peer_alice") && ids.has("peer_bob")) {
                return Array.from(ids).sort();
              }
            }
            await new Promise((r) => setTimeout(r, 15));
          }
          return [];
        });

      const peersOnA = await waitForTwoPeers(pageA);
      const peersOnB = await waitForTwoPeers(pageB);
      expect(peersOnA).toEqual(["peer_alice", "peer_bob"]);
      expect(peersOnB).toEqual(["peer_alice", "peer_bob"]);

      // Clear pageB's event buffer before the 5-broadcast latency test while pageB stays completely idle
      await pageB.evaluate(() => {
        window.__tonaCollabEvents = [];
        window.__tonaCollabFiveReceivedAtMs = undefined;
      });

      // 2. While pageB is completely idle (sending zero frames), pageA sends 5 collaborative actions
      const sentAtMs = await pageA.evaluate(() => {
        const ws = window.__tonaCollabWs;
        if (!ws) throw new Error("Missing pageA WebSocket");
        const sentStart = Date.now();

        // (a) surgical_edit
        ws.send(
          JSON.stringify({
            type: "surgical_edit",
            op: {
              peer_id: "peer_alice",
              base_revision: 1,
              start_byte: 0,
              end_byte: 8,
              replacement_text: "bpm: 132",
              description: "Set BPM to 132",
            },
          }),
        );

        // (b) 30 Hz presence_frame with active_knob_drag on lead.lpf.cutoff
        ws.send(
          JSON.stringify({
            type: "presence_frame",
            frame: {
              peer_id: "peer_alice",
              display_name: "@alice",
              color_hex: "#EC4899",
              avatar_head: "A",
              cursor_line: 7,
              cursor_col: 14,
              selected_track_id: "lead",
              active_knob_drag: {
                track_id: "lead",
                device_idx: 0,
                param_id: "lead.lpf.cutoff",
                normalized_value: 0.84,
                formatted_value: "2640 Hz",
              },
            },
          }),
        );

        // (c) create_comment_pin mapped to .tona line 4, device_card lead:lpf
        ws.send(
          JSON.stringify({
            type: "create_comment_pin",
            thread: {
              id: "comment_e2e_lpf_1",
              session_hash: "e2ecollab01",
              author_peer_id: "peer_alice",
              author_name: "@alice",
              author_color: "#EC4899",
              created_at_ms: 1720000001000,
              anchor: {
                type: "code_span",
                relative_file_path: "main.tona",
                start_line: 4,
                end_line: 4,
              },
              anchor_beat: 0.0,
              audio_preview_id: "preview_e2e_lpf_1",
              preview_sha256: "e2e_preview_sha",
              preview_pcm: [0.0, 0.0],
              file_path: "main.tona",
              line: 4,
              track_id: "lead",
              bar_beat: null,
              element_kind: "device_card",
              element_id: "lead:lpf",
              device_id: "lpf",
              status: "open",
              messages: [
                {
                  id: "comment_e2e_lpf_1_msg0",
                  author_peer_id: "peer_alice",
                  author_name: "@alice",
                  content_markdown: "Automate lpf cutoff here",
                  timestamp_ms: 1720000001000,
                  mentioned_peer_ids: [],
                },
              ],
            },
          }),
        );

        // (d) reply_comment_thread
        ws.send(
          JSON.stringify({
            type: "reply_comment_thread",
            thread_id: "comment_e2e_lpf_1",
            reply_id: "reply_e2e_1",
            author_peer_id: "peer_alice",
            author_name: "@alice",
            content_markdown: "Added 4-bar sweep on lpf",
            timestamp_ms: 1720000002000,
          }),
        );

        // (e) send_chat_message
        ws.send(
          JSON.stringify({
            type: "send_chat_message",
            message: {
              id: "chat_e2e_1",
              session_hash: "e2ecollab01",
              author_peer_id: "peer_alice",
              author_name: "@alice",
              author_color: "#EC4899",
              text: "Filter sweep sounds huge on @line:4 #lead",
              timestamp_ms: 1720000003000,
              referenced_line: 4,
              referenced_track_id: "lead",
            },
          }),
        );
        return sentStart;
      });

      const { events: receivedOnIdleB, elapsedMs } = await pageB.evaluate(
        async (sentStart: number) => {
          const deadline = performance.now() + 2_000;
          while (performance.now() < deadline) {
            if (window.__tonaCollabFiveReceivedAtMs !== undefined) {
              return {
                events: window.__tonaCollabEvents ?? [],
                elapsedMs: Math.max(
                  0,
                  window.__tonaCollabFiveReceivedAtMs - sentStart,
                ),
              };
            }
            await new Promise((r) => setTimeout(r, 5));
          }
          return {
            events: window.__tonaCollabEvents ?? [],
            elapsedMs: Math.max(
              0,
              (window.__tonaCollabFiveReceivedAtMs ?? Date.now()) - sentStart,
            ),
          };
        },
        sentAtMs,
      );
      expect(elapsedMs).toBeLessThan(500);

      const editEv = receivedOnIdleB.find((e) => e.type === "edit_applied");
      expect(editEv).toBeDefined();
      expect(editEv?.source).toContain("bpm: 132");

      const presenceEv = receivedOnIdleB.find(
        (e) => e.type === "presence_frame_broadcast",
      );
      expect(presenceEv?.frame?.active_knob_drag?.param_id).toBe(
        "lead.lpf.cutoff",
      );

      const commentEvs = receivedOnIdleB.filter(
        (e) => e.type === "comment_thread_updated",
      );
      expect(commentEvs.length).toBeGreaterThanOrEqual(2);
      const latestThread = commentEvs[commentEvs.length - 1]?.thread;
      expect(latestThread?.line).toBe(4);
      expect(latestThread?.element_kind).toBe("device_card");
      expect(latestThread?.element_id).toBe("lead:lpf");
      expect(latestThread?.messages.length).toBe(2);

      const chatEv = receivedOnIdleB.find(
        (e) => e.type === "chat_message_broadcast",
      );
      expect(chatEv?.message?.text).toBe(
        "Filter sweep sounds huge on @line:4 #lead",
      );
      expect(chatEv?.message?.referenced_line).toBe(4);
      expect(chatEv?.message?.referenced_track_id).toBe("lead");

      // 3. Inserting 2 newline lines at byte 0 from pageA via surgical_edit shifts the comment thread's line from 4 to 6
      await pageB.evaluate(() => {
        window.__tonaCollabEvents = [];
      });

      await pageA.evaluate(() => {
        window.__tonaCollabWs?.send(
          JSON.stringify({
            type: "surgical_edit",
            op: {
              peer_id: "peer_alice",
              base_revision: 2,
              start_byte: 0,
              end_byte: 0,
              replacement_text: "// header line 1\n// header line 2\n",
              description: "Insert 2 header lines at byte 0",
            },
          }),
        );
      });

      const rebasedLineOnB = await pageB.evaluate(async () => {
        const findRebasedLine = () => {
          const events = window.__tonaCollabEvents ?? [];
          const rebasedEv = events.find(
            (e) =>
              e.type === "comment_thread_updated" &&
              e.thread?.id === "comment_e2e_lpf_1" &&
              e.thread?.line === 6,
          );
          return rebasedEv?.thread?.line ?? null;
        };
        const deadline = performance.now() + 2_000;
        while (performance.now() < deadline) {
          const line = findRebasedLine();
          if (line !== null) {
            return line;
          }
          await new Promise((r) => setTimeout(r, 10));
        }
        return findRebasedLine();
      });

      expect(rebasedLineOnB).toBe(6);
    } finally {
      await contextA.close();
      await contextB.close();
    }
  });
});
