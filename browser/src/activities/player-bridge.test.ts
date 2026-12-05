import { describe, expect, test } from "bun:test";
import { collect } from "./collector";
import { PlayerBridge, SILENT_MS, parsePlayerMessage, type FrameLike } from "./player-bridge";

const SOURCE = { name: "the iframe's window" };
const PLAYER = "https://player.example";
/** What the page's Activity declared in `players`. */
const SOURCES: ReadonlySet<string> = new Set(["alpha", "beta", "gamma", "delta"]);
const parse = (data: unknown) => parsePlayerMessage(data, SOURCES);

function frame(
  src: string,
  window: unknown = SOURCE,
): FrameLike & { isConnected: boolean; src: string } {
  return { contentWindow: window as Window, src, isConnected: true };
}

/** What a player that names its events in `name` sends, cut to the fields that matter. */
const alpha = (name: string, state: Record<string, unknown>) => ({
  source: "alpha",
  version: 1,
  type: "event",
  name,
  data: {
    mediaId: "title-1",
    episode: 1,
    language: "sub",
    providerId: "main",
    currentTime: 0,
    duration: 1447.04,
    paused: false,
    playbackRate: 1,
    ...state,
  },
});
/** What a player that streams its time sends, tagged by `type`, several times a second while it plays. */
const log = (currentTime: number, duration = 1447.04) => ({
  type: "gamma",
  currentTime,
  duration,
});
/** What a player that sends `type: "event"` sends: its state in every event, `timeupdate` while it plays. */
const SECOND = "https://embed.example";
const beta = (event: string, state: Record<string, unknown>) => ({
  source: "beta",
  version: 1,
  playerId: "14f8f73d-fba4-4465-bf9b-bbb80a48d1f8",
  type: "event",
  event,
  data: {
    currentTime: 0,
    duration: 1475.2255,
    paused: false,
    buffered: [],
    ended: false,
    seeking: false,
    readyState: 4,
    rate: 1,
    ...state,
  },
});

const bridgeFor = (src: string) => {
  const frames = [frame(src)];
  return new PlayerBridge(() => frames);
};

const T0 = 1_700_000_000_000;
const send = (
  bridge: PlayerBridge,
  data: unknown,
  now: number,
  origin = PLAYER,
  source: unknown = SOURCE,
  sources: ReadonlySet<string> = SOURCES,
) => bridge.accept({ data, source, origin }, now, sources);

describe("what a player's message says", () => {
  test("a player that names its events says where it is, and whether it's paused, in every one", () => {
    expect(parse(alpha("progress", { currentTime: 5.06 }))).toEqual({
      type: "reading",
      time: 5.06,
      duration: 1447.04,
      paused: false,
      rate: 1,
      stream: false,
      seeked: false,
    });
    expect(parse(alpha("pause", { paused: true, currentTime: 14.9 }))).toMatchObject({
      paused: true,
      time: 14.9,
    });
    expect(parse(alpha("seeked", { currentTime: 600 }))).toMatchObject({
      time: 600,
      seeked: true,
    });
    expect(parse(alpha("progress", { playbackRate: 2 }))).toMatchObject({ rate: 2 });
    expect(parse(alpha("ended", { paused: false, currentTime: 1447 }))).toMatchObject({
      paused: true,
    });
  });

  test("a command's answer carries its state one level down, and isn't a report", () => {
    expect(
      parse({
        ...alpha("command-result", {}),
        data: { ok: true, state: { currentTime: 3 } },
      }),
    ).toBeNull();
  });

  test("a new source drops what was known", () => {
    expect(parse(alpha("providerchange", { language: "dub" }))).toEqual({
      type: "reset",
    });
  });

  test("a player that sends `type: event` says where it is, and whether it's paused, in each event", () => {
    expect(parse(beta("timeupdate", { currentTime: 37.03 }))).toEqual({
      type: "reading",
      time: 37.03,
      duration: 1475.2255,
      paused: false,
      rate: 1,
      stream: false,
      seeked: false,
    });
    expect(parse(beta("pause", { paused: true, currentTime: 603.8 }))).toMatchObject({
      paused: true,
      time: 603.8,
    });
    expect(parse(beta("seeked", { paused: true, currentTime: 600 }))).toMatchObject({
      time: 600,
      seeked: true,
    });
    expect(parse(beta("playing", { currentTime: 600.1 }))).toMatchObject({
      paused: false,
    });
    expect(parse(beta("ended", { currentTime: 1475.2, ended: true }))).toMatchObject({
      paused: true,
    });
    expect(parse(beta("ready", { currentTime: 0, duration: null, paused: true }))).toEqual({
      type: "reading",
      time: 0,
      paused: true,
      rate: 1,
      stream: false,
      seeked: false,
    });
  });

  test("a player's responses, loading and settings say nothing about the clock", () => {
    for (const data of [
      beta("seeking", { currentTime: 600 }),
      beta("settings.change", {}),
      beta("loading", {}),
      { ...beta("timeupdate", {}), type: "response", id: "a", ok: true },
      { ...beta("timeupdate", {}), data: undefined },
      beta("timeupdate", { currentTime: "37" }),
    ]) {
      expect(parse(data)).toBeNull();
    }
  });

  test("a declared time stream is a reading with nothing about pausing", () => {
    expect(parse(log(1.12))).toEqual({
      type: "reading",
      time: 1.12,
      duration: 1447.04,
      stream: true,
      seeked: false,
    });
    expect(
      parse({
        channel: "delta",
        event: "time",
        time: 2.5,
        duration: 1447,
        percent: 0.2,
      }),
    ).toMatchObject({ time: 2.5, stream: true });
  });

  test("a player nobody declared says nothing, however it names itself", () => {
    expect(parsePlayerMessage(alpha("progress", { currentTime: 5 }))).toBeNull();
    expect(
      parsePlayerMessage(beta("timeupdate", { currentTime: 5 }), new Set(["alpha"])),
    ).toBeNull();
    expect(
      parsePlayerMessage(alpha("progress", { currentTime: 5 }), new Set(["alpha"])),
    ).toMatchObject({
      time: 5,
    });
  });

  test("a time stream nobody declared, or another event of a declared one, says nothing", () => {
    expect(parsePlayerMessage(log(1.12))).toBeNull();
    expect(parsePlayerMessage(log(1.12), new Set(["delta"]))).toBeNull();
    expect(parsePlayerMessage(log(1.12), new Set(["gamma"]))).toMatchObject({ stream: true });
    expect(parse({ channel: "delta", event: "ready", time: 2.5, duration: 1447 })).toBeNull();
  });

  test("anything else, or anything out of range, says nothing", () => {
    for (const data of [
      null,
      "gamma",
      { playerStatus: "Playing" },
      { event: "PLAYER_READY" },
      { source: "alpha", version: 2, name: "progress", data: { currentTime: 1 } },
      { source: "alpha", version: 1, name: "settingschange", data: { currentTime: 1 } },
      alpha("progress", { currentTime: -1 }),
      alpha("progress", { currentTime: Number.POSITIVE_INFINITY }),
      alpha("progress", { currentTime: "5" }),
      log(1e12),
      { type: "gamma", currentTime: Number.NaN },
    ]) {
      expect(parse(data)).toBeNull();
    }
    expect(parse(alpha("progress", { duration: -5, playbackRate: 0 }))).toEqual({
      type: "reading",
      time: 0,
      paused: false,
      stream: false,
      seeked: false,
    });
  });
});

describe("the player bridge", () => {
  test("nothing has played until a frame says so", () => {
    expect(bridgeFor(`${PLAYER}/e/1/1`).clock(T0)).toBeNull();
  });

  test("a declared player gives the clock while it plays: where it is, as when it started and will end", () => {
    const bridge = bridgeFor(`${PLAYER}/e/1/1?lang=sub`);
    expect(send(bridge, alpha("progress", { currentTime: 600 }), T0)).toBe(true);
    expect(bridge.clock(T0)).toEqual({
      playing: true,
      duration: 1447.04,
      start: T0 - 600_000,
      end: T0 - 600_000 + 1447_000,
    });
    expect(bridge.clock(T0 + 3000)).toEqual(bridge.clock(T0));
    expect(send(bridge, alpha("progress", { currentTime: 605.1 }), T0 + 5100)).toBe(false);
    expect(bridge.clock(T0 + 5100)?.start).toBe(T0 - 600_000);
  });

  test("a pause has no clock, and a seek or a resume makes a new one", () => {
    const bridge = bridgeFor(`${PLAYER}/e/1/1`);
    send(bridge, alpha("progress", { currentTime: 600 }), T0);
    expect(send(bridge, alpha("pause", { paused: true, currentTime: 614.9 }), T0 + 14_900)).toBe(
      true,
    );
    expect(bridge.clock(T0 + 60_000)).toEqual({ playing: false, duration: 1447.04 });
    expect(send(bridge, alpha("seeked", { paused: true, currentTime: 100 }), T0 + 61_000)).toBe(
      true,
    );
    expect(send(bridge, alpha("play", { paused: false, currentTime: 100 }), T0 + 61_000)).toBe(
      true,
    );
    expect(bridge.clock(T0 + 61_000)?.start).toBe(T0 + 61_000 - 100_000);
    expect(send(bridge, alpha("seeked", { currentTime: 900 }), T0 + 70_000)).toBe(true);
    expect(bridge.clock(T0 + 70_000)?.start).toBe(T0 + 70_000 - 900_000);
  });

  test("a faster player is further along sooner, so it ends sooner", () => {
    const bridge = bridgeFor(`${PLAYER}/e/1/1`);
    send(bridge, alpha("progress", { currentTime: 610, playbackRate: 2 }), T0);
    expect(bridge.clock(T0)).toMatchObject({ start: T0 - 305_000, end: T0 - 305_000 + 724_000 });
  });

  test("a different Sub/Dub or server is a new source: the old clock is dropped until it plays", () => {
    const frames = [frame(`${PLAYER}/e/1/1?lang=sub&t=0`)];
    const bridge = new PlayerBridge(() => frames);
    send(bridge, alpha("progress", { currentTime: 10 }), T0);
    expect(bridge.clock(T0)?.playing).toBe(true);

    expect(send(bridge, alpha("providerchange", { language: "dub" }), T0 + 1000)).toBe(true);
    expect(bridge.clock(T0 + 1000)).toBeNull();
    frames[0]!.src = `${PLAYER}/e/1/1?lang=dub&t=10`;
    send(bridge, alpha("ready", { language: "dub", paused: true }), T0 + 2000);
    send(bridge, alpha("seeked", { language: "dub", paused: true, currentTime: 10 }), T0 + 2400);
    send(bridge, alpha("play", { language: "dub", currentTime: 10 }), T0 + 2400);
    expect(bridge.clock(T0 + 2400)).toMatchObject({
      playing: true,
      start: Math.round((T0 + 2400 - 10_000) / 1000) * 1000,
    });
  });

  test("a frame pointed somewhere else, or taken away, takes its clock with it", () => {
    const frames = [frame(`${PLAYER}/e/1/1`)];
    const bridge = new PlayerBridge(() => frames);
    send(bridge, alpha("progress", { currentTime: 10 }), T0);

    frames[0]!.src = `${PLAYER}/e/1/2`; // The next episode.
    expect(bridge.clock(T0 + 100)).toBeNull();

    send(bridge, alpha("progress", { currentTime: 5 }), T0 + 5000);
    expect(bridge.clock(T0 + 5000)?.playing).toBe(true);
    frames[0]!.isConnected = false; // The player was removed.
    expect(bridge.clock(T0 + 5100)).toBeNull();
  });

  test("a single-page site moving on drops what the old page's player said", () => {
    const frames = [frame(`${PLAYER}/e/1/1`)];
    let where = "/watch/show-1-episode-1";
    const bridge = new PlayerBridge(
      () => frames,
      () => where,
    );
    send(bridge, alpha("progress", { currentTime: 798 }), T0);
    expect(bridge.clock(T0)?.playing).toBe(true);

    where = "/watch/show-1-episode-2";
    expect(bridge.clock(T0 + 1500)).toBeNull();

    frames[0] = frame(`${PLAYER}/e/1/2`);
    send(bridge, alpha("progress", { currentTime: 5 }), T0 + 8000);
    expect(bridge.clock(T0 + 8000)).toMatchObject({ playing: true, start: T0 + 8000 - 5000 });
  });

  test("a time stream plays while it's talking, and has paused when it goes quiet", () => {
    const bridge = bridgeFor("https://stream.example/stream/1/sub");
    for (let step = 0; step < 4; step++) {
      send(bridge, log(1 + step * 0.26), T0 + step * 260, "https://stream.example");
    }
    const talking = bridge.clock(T0 + 800);
    expect(talking).toMatchObject({ playing: true, duration: 1447.04 });
    expect(talking?.start).toBe(Math.round((T0 + 780 - 1780) / 1000) * 1000);

    const quiet = bridge.clock(T0 + 780 + SILENT_MS + 1);
    expect(quiet).toEqual({ playing: false, duration: 1447.04 });
    send(bridge, log(1.8), T0 + 10_000, "https://stream.example");
    expect(bridge.clock(T0 + 10_000)?.playing).toBe(true);
  });

  test("a declared player gives the clock from its time updates, and a pause or seek makes a new one", () => {
    const frames = [frame(`${SECOND}/s-1/21/2/sub?autostart=1&ts=0&parentOrigin=site`)];
    const bridge = new PlayerBridge(() => frames);
    expect(send(bridge, beta("play", { currentTime: 0.09 }), T0, SECOND)).toBe(true);
    expect(send(bridge, beta("timeupdate", { currentTime: 37.03 }), T0 + 36_940, SECOND)).toBe(
      false,
    );
    expect(bridge.clock(T0 + 37_000)).toEqual({
      playing: true,
      duration: 1475.2255,
      start: T0,
      end: T0 + 1_475_000,
    });

    expect(
      send(bridge, beta("pause", { paused: true, currentTime: 40 }), T0 + 40_000, SECOND),
    ).toBe(true);
    expect(bridge.clock(T0 + 41_000)).toEqual({ playing: false, duration: 1475.2255 });

    expect(
      send(bridge, beta("seeked", { paused: true, currentTime: 600 }), T0 + 42_000, SECOND),
    ).toBe(true);
    expect(send(bridge, beta("play", { currentTime: 600 }), T0 + 50_000, SECOND)).toBe(true);
    expect(bridge.clock(T0 + 50_000)?.start).toBe(T0 - 550_000);
  });

  test("a player that only says it's playing has no clock to give", () => {
    // Some embeds send { playerStatus: "Playing" } and nothing else.
    const bridge = bridgeFor("https://other.example/e/abc?v=1");
    expect(send(bridge, { playerStatus: "Playing" }, T0, "https://other.example")).toBe(false);
    expect(bridge.clock(T0)).toBeNull();
  });

  test("a frame whose player the Activity didn't declare can't set the clock", () => {
    const bridge = bridgeFor(`${PLAYER}/e/1/1`);
    const report = alpha("play", { currentTime: 10 });
    expect(send(bridge, report, T0, PLAYER, SOURCE, new Set())).toBe(false);
    expect(send(bridge, report, T0, PLAYER, SOURCE, new Set(["beta"]))).toBe(false);
    expect(bridge.clock(T0)).toBeNull();
    expect(send(bridge, report, T0, PLAYER, SOURCE, new Set(["alpha"]))).toBe(true);
  });

  test("only the page's own iframes, from the origin they loaded, can speak", () => {
    const other = { name: "another window" };
    const bridge = bridgeFor(`${PLAYER}/e/1/1`);
    const report = alpha("progress", { currentTime: 10 });

    expect(send(bridge, report, T0, "https://evil.example")).toBe(false); // Not the frame's origin.
    expect(send(bridge, report, T0, PLAYER, other)).toBe(false); // Not one of the page's frames (the page itself, a popup).
    expect(send(bridge, report, T0, PLAYER, null)).toBe(false);
    expect(bridge.clock(T0)).toBeNull();

    const gone = new PlayerBridge(() => [{ ...frame(`${PLAYER}/e/1/1`), isConnected: false }]);
    expect(send(gone, report, T0)).toBe(false);
    const empty = new PlayerBridge(() => [{ ...frame(""), src: "" }]);
    expect(send(empty, report, T0, "")).toBe(false);
  });
});

describe("the collector with a player in a frame", () => {
  const doc = (media: unknown[] = []) =>
    ({ querySelectorAll: () => media, querySelector: () => null, images: [] }) as unknown as Pick<
      Document,
      "querySelector" | "querySelectorAll" | "images"
    >;
  const clock = { playing: true, duration: 1447.04, start: T0 - 600_000, end: T0 + 847_000 };

  test("the frame's clock is the clock, as a video's", () => {
    expect(collect(["media"], doc(), {}, T0, clock)).toEqual({
      media: {
        kind: "video",
        playing: true,
        duration: 1447.04,
        start: T0 - 600_000,
        end: T0 + 847_000,
      },
    });
  });

  test("it outranks what the page's own elements say (a muted background video, say)", () => {
    const hero = [{ localName: "video", paused: false, currentTime: 3, duration: 20 }];
    expect(collect(["media"], doc(hero), {}, T0).media).toMatchObject({
      playing: true,
      duration: 20,
    });
    expect(
      collect(["media"], doc(hero), {}, T0, { playing: false, duration: 1447.04 }).media,
    ).toEqual({
      kind: "video",
      playing: false,
      duration: 1447.04,
    });
  });

  test("with no frame having spoken, nothing changes; without 'media' granted, it adds nothing", () => {
    expect(collect(["media"], doc(), {}, T0, null)).toEqual({});
    expect(collect(["thumbnails"], doc(), {}, T0, clock)).toEqual({});
  });
});
