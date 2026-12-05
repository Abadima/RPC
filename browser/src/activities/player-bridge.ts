/**
 * Players in an iframe, which the collector can't reach: the embedding page
 * hears their clock over `postMessage`, and so does the collector, which reads
 * those reports and nothing else (no frame markup, no stream, no commands).
 *
 * Parousia knows no player by name: one is heard only if the page's Activity
 * declared its tag in `players`, the value of its messages' `source`,
 * `channel` or `type`. Two kinds of message count:
 *
 * - A player that names itself in `source`: `{ source, version: 1, ... }`,
 *   with its whole state in `data` (or `data.state`) on `ready`, `play`,
 *   `playing`, `pause`, `seeked`, `progress`, `timeupdate` and `ended`, and the
 *   event's name in `name` or, as `type: "event"`, in `event`. Its replies to
 *   commands (`type: "response"`) say nothing about the clock, and
 *   `providerchange` replaces the source.
 * - A time stream, tagged by `channel` or `type`: `{ currentTime, duration }`
 *   (or `{ event: "time", time, duration }`) several times a second while
 *   playing, so silence is a pause.
 *
 * A message counts only from an iframe of this document, from the origin it was
 * loaded from, and everything in it is bounded.
 */

export interface PlayerClock {
  playing: boolean;
  /** Seconds, when the player said. */
  duration?: number;
  /** While playing, in Unix milliseconds, at normal clock speed whatever the player's own. */
  start?: number;
  end?: number;
}

export type PlayerEvent =
  | {
      type: "reading";
      time: number;
      duration?: number;
      paused?: boolean;
      rate?: number;
      stream: boolean;
      seeked: boolean;
    }
  /** The source is being replaced: nothing known about it holds. */
  | { type: "reset" };

/** Longest item believed: a week of seconds. A page can send anything. */
const MAX_SECONDS = 7 * 24 * 3600;
const MAX_RATE = 16;
/** A time stream that goes quiet this long has paused; its reports come several times a second. */
export const SILENT_MS = 2000;

const isObject = (value: unknown): value is Record<string, unknown> =>
  typeof value === "object" && value !== null && !Array.isArray(value);
const seconds = (value: unknown): number | undefined =>
  typeof value === "number" && Number.isFinite(value) && value >= 0 && value <= MAX_SECONDS
    ? value
    : undefined;

/** The events of a player that names itself that say where it is. */
const READINGS: ReadonlySet<string> = new Set([
  "ready",
  "play",
  "playing",
  "pause",
  "seeked",
  "progress",
  "timeupdate",
  "ended",
]);

const speed = (value: unknown): number | undefined =>
  typeof value === "number" && Number.isFinite(value) && value > 0 && value <= MAX_RATE
    ? value
    : undefined;

/** A player's state as the event `name` carried it. */
function readingOf(name: string, state: Record<string, unknown>): PlayerEvent | null {
  const time = seconds(state.currentTime);
  if (time === undefined) return null;
  const duration = seconds(state.duration);
  const rate = speed(state.playbackRate) ?? speed(state.rate);
  const paused =
    typeof state.paused === "boolean"
      ? state.paused
      : name === "pause" || name === "ended" || name === "ready"
        ? true
        : name === "play" || name === "playing"
          ? false
          : undefined;
  return {
    type: "reading",
    time,
    ...(duration !== undefined && duration > 0 && { duration }),
    ...(paused !== undefined && { paused: name === "ended" ? true : paused }),
    ...(rate !== undefined && { rate }),
    stream: false,
    seeked: name === "seeked",
  };
}

export function parsePlayerMessage(
  data: unknown,
  sources: ReadonlySet<string> = new Set(),
): PlayerEvent | null {
  if (!isObject(data)) return null;

  if (typeof data.source === "string" && sources.has(data.source)) {
    if (data.version !== 1) return null;
    const name =
      typeof data.name === "string" ? data.name : data.type === "event" ? data.event : null;
    if (typeof name !== "string") return null;
    if (name === "providerchange") return { type: "reset" };
    if (!READINGS.has(name) || !isObject(data.data)) return null;
    return readingOf(name, isObject(data.data.state) ? data.data.state : data.data);
  }

  const tagged = (tag: unknown): boolean => typeof tag === "string" && sources.has(tag);
  if (!tagged(data.channel) && !tagged(data.type)) return null;
  if (data.event !== undefined && data.event !== "time") return null;
  const streamed = seconds(data.currentTime ?? data.time);
  if (streamed === undefined) return null;
  const duration = seconds(data.duration);
  return {
    type: "reading",
    time: streamed,
    ...(duration !== undefined && duration > 0 && { duration }),
    stream: true,
    seeked: false,
  };
}

interface Reading {
  time: number;
  duration?: number;
  paused: boolean;
  rate: number;
  stream: boolean;
  at: number;
}

export type FrameLike = Pick<HTMLIFrameElement, "contentWindow" | "src" | "isConnected">;

export class PlayerBridge {
  #frame: FrameLike | null = null;
  #src = "";
  #reading: Reading | null = null;
  #page = "";

  /** `where` is the page's address, so a report is about the page it came in on, not the one a single-page site has moved on to. */
  constructor(
    private readonly frames: () => Iterable<FrameLike>,
    private readonly where: () => string = () => "",
  ) {}

  /**
   * Takes a `message` event. Returns whether it changed what's playing in a
   * way worth reporting now (a pause, a seek, a new source), not just a
   * reading that moves the clock along.
   */
  accept(
    event: { data: unknown; source: unknown; origin: string },
    now: number,
    sources: ReadonlySet<string> = new Set(),
  ): boolean {
    const parsed = parsePlayerMessage(event.data, sources);
    if (parsed === null || event.source === null || event.source === undefined) return false;
    const frame = [...this.frames()].find(
      (candidate) => candidate.isConnected && candidate.contentWindow === event.source,
    );
    if (!frame) return false;
    try {
      if (new URL(frame.src).origin !== event.origin) return false;
    } catch {
      return false;
    }

    // Another frame, or the same one pointed somewhere else: what was known is about something gone.
    const same = frame === this.#frame && frame.src === this.#src;
    if (!same) this.#reading = null;
    this.#frame = frame;
    this.#src = frame.src;
    this.#page = this.where();

    if (parsed.type === "reset") {
      const had = this.#reading !== null;
      this.#reading = null;
      return had;
    }

    const before = this.#reading;
    const paused = parsed.stream ? false : (parsed.paused ?? before?.paused ?? true);
    this.#reading = {
      time: parsed.time,
      duration: parsed.duration ?? before?.duration,
      paused,
      rate: parsed.rate ?? before?.rate ?? 1,
      stream: parsed.stream,
      at: now,
    };
    return before === null || before.paused !== paused || parsed.seeked;
  }

  /** What the player's last report makes of the clock at `now`, or `null` if no player has spoken (or the one that did is gone). */
  clock(now: number): PlayerClock | null {
    const frame = this.#frame;
    if (!frame || !frame.isConnected || frame.src !== this.#src || this.where() !== this.#page) {
      this.#frame = null;
      this.#reading = null;
      return null;
    }
    const reading = this.#reading;
    if (!reading) return null;

    const playing = !reading.paused && (!reading.stream || now - reading.at <= SILENT_MS);
    const clock: PlayerClock = { playing };
    if (reading.duration !== undefined) clock.duration = reading.duration;
    if (playing) {
      // Whole seconds, as the collector gives elsewhere, so the clock's own jitter isn't a change.
      const start = Math.round((reading.at - (reading.time * 1000) / reading.rate) / 1000) * 1000;
      clock.start = start;
      if (reading.duration !== undefined) {
        clock.end = start + Math.round(reading.duration / reading.rate) * 1000;
      }
    }
    return clock;
  }
}
