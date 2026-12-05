import type {
  Activity,
  ActivityInfo,
  ActivitySource,
  PageDataKind,
  SettingValue,
} from "../core/activity";
import { matchPatterns } from "../core/match-pattern";
import type { PageImage, PageMedia, RegisteredActivity, SettingValues } from "../core/registry";

/**
 * One Activity, from either source, as the build normalized it
 * (scripts/activities/): what the dashboard lists (`info`), how it recognizes
 * its pages (`match`), and, for PreMiD's, the script it runs in them. Native
 * and PreMiD Activities go through the same discovery, catalog, matching,
 * settings, and site access; only how each turns a page into an Activity
 * differs, and that's the one place they're told apart.
 */
export interface ActivityManifest {
  info: ActivityInfo;
  match: ActivityMatch;
  script?: PageScript;
}

/**
 * Match patterns (a native Activity's `matches`), or a regular expression
 * over the whole URL (a PreMiD Activity's `regExp`).
 */
export type ActivityMatch = { patterns: string[] } | { regExp: string };

export interface PageScript {
  /** Packaged as `activities/premid/<file>.js`, and `<file>.iframe.js` for iframes. */
  file: string;
  /** Present when it has an iframe script: the iframes it runs in (`iFrameRegExp`), or `null` for any. */
  iframe?: { regExp: string | null };
  /** Every Discord Application its source names; the first is its default. */
  clientIds: string[];
  /** Settings with no choice here: its language picker, since Parousia shows PreMiD's strings in English. */
  fixed?: Record<string, SettingValue>;
}

/** What a native Activity's `detect` sees (Activity API version 1, `src/core/api.ts`). */
export interface NativePage {
  readonly url: URL;
  readonly title: string;
  /** The page data kinds it has on this page: declared, not switched off, and the site granted. */
  readonly granted: readonly PageDataKind[];
  /** With `media` granted: what's playing, when the page says. */
  readonly media?: PageMedia;
  /** With `thumbnails` granted: an image of what's shown, when the page has one. */
  readonly thumbnail?: string;
  /** With `thumbnails` granted: the page's loaded `https` images (a few, in page order), for a cover or an avatar its address names. */
  readonly images?: readonly PageImage[];
}

/** What a native Activity's `activity.ts` exports as its default. */
export interface NativeModule {
  detect(page: NativePage, settings: SettingValues): Activity | null;
}

/** Longer URLs aren't tested, which bounds how long any pattern can run. */
const MAX_URL = 2048;

/**
 * The matcher a manifest's `match` compiles to. One this browser can't
 * compile matches nothing, rather than throwing and taking the tab's
 * presence down with it.
 */
export function compileMatch(match: ActivityMatch): (url: URL) => boolean {
  if ("patterns" in match) {
    try {
      return matchPatterns(match.patterns);
    } catch {
      return () => false;
    }
  }
  let pattern: RegExp;
  try {
    pattern = new RegExp(match.regExp);
  } catch {
    return () => false;
  }
  return (url) => url.href.length <= MAX_URL && pattern.test(url.href);
}

/**
 * An Activity for the registry. A native one runs its `detect` on the URL and
 * title (and the page data it's granted); a PreMiD one shows what its script
 * in the page reported. Where an Activity that reads pages has no access, the
 * runtime doesn't reach it at all (see `canRun`).
 */
export function registered(manifest: ActivityManifest, module?: NativeModule): RegisteredActivity {
  const { info } = manifest;
  const matcher = compileMatch(manifest.match);
  if (module) {
    return {
      info,
      matcher,
      detect: (page, settings) => {
        const activity = module.detect(
          {
            url: page.url,
            title: page.title,
            granted: page.granted ?? [],
            ...(page.data?.media && { media: page.data.media }),
            ...(page.data?.thumbnail && { thumbnail: page.data.thumbnail }),
            ...(page.data?.images && { images: page.data.images }),
          },
          settings,
        );
        return activity && { ...activity, id: info.id };
      },
    };
  }
  return {
    info,
    matcher,
    detect: (page) => (page.reported?.id === info.id ? page.reported : null),
  };
}

// The packaged files (the build writes them; see scripts/activities/build.ts).

/**
 * Every Activity's catalog entry, both sources, for the dashboard's list:
 * what it shows, searches, and needs to turn one on (`catalogEntry`). The
 * rest (settings, page data, Discord Applications) is in each manifest.
 */
export const CATALOG_PATH = "activities/catalog.json";
/**
 * Which Activities cover each site, by host name, for the popup to find the
 * one for a tab: a line per host (`host`, then the ids, tab-separated). It's
 * searched as text rather than parsed, since reading one host shouldn't cost
 * an object for every site.
 */
export const HOSTS_PATH = "activities/hosts.txt";
export const COLLECTOR_PATH = "activities/collector.js";
export const PREMID_RUNTIME_PATH = "activities/premid/runtime.js";
/** PreMiD Activities' descriptions in one language (`{ [id]: text }`), for the languages PreMiD's own metadata has them in. */
export const descriptionsPath = (language: string): string =>
  `activities/descriptions/${language}.json`;

/**
 * Manifests are packaged a file per first letter of the Activity's name
 * (`activities/manifests/<letter>.json`, `{ [id]: manifest }`): few files
 * instead of one for each of 1,400, and a manifest is found from its id
 * alone, with no index to keep in memory.
 */
export function manifestShard(id: string): string {
  const name = id.startsWith(PREMID_ID_PREFIX) ? id.slice(PREMID_ID_PREFIX.length) : id;
  const first = name.normalize("NFKD").charAt(0).toLowerCase();
  return /^[a-z0-9]$/.test(first) ? first : "_";
}
export const shardFile = (letter: string): string => `activities/manifests/${letter}.json`;
export const shardPath = (id: string): string => shardFile(manifestShard(id));

/** An Activity as the catalog lists it: everything but what only its own page needs. */
export function catalogEntry(info: ActivityInfo): ActivityInfo {
  const {
    settings: _settings,
    data: _data,
    players: _players,
    discordClientId: _discordClientId,
    version: _version,
    ...entry
  } = info;
  return entry;
}

/**
 * An Activity as its manifest carries it: without the description and
 * keywords the catalog already lists, which only the dashboard's search and
 * cards use (it joins them back on from the catalog).
 */
export function manifestInfo(info: ActivityInfo): ActivityInfo {
  const { description: _description, keywords: _keywords, ...entry } = info;
  return entry;
}

export function scriptPaths(script: PageScript): { page: string[]; frame: string[] } {
  return {
    page: [PREMID_RUNTIME_PATH, `activities/premid/${script.file}.js`],
    frame: script.iframe ? [PREMID_RUNTIME_PATH, `activities/premid/${script.file}.iframe.js`] : [],
  };
}

/**
 * Where `activities/premid/runtime.js` leaves its bridge, in the
 * content-script world (pages can't see it), for each wrapped PreMiD
 * Activity script to `bind` to.
 */
export const BRIDGE_KEY = "__pmd";

/** Every PreMiD Activity's id is its service name under this prefix: `premid:YouTube`. */
export const PREMID_ID_PREFIX = "premid:";
export const premidId = (service: string): string => `${PREMID_ID_PREFIX}${service}`;

export interface Catalog {
  /** The revision of each source the build used: its pin (see activity-sources.json). */
  sources: Record<string, string>;
  activities: ActivityInfo[];
}

// Reading packaged files back: they're this build's own output, but the
// shape is checked anyway, and anything without it is skipped.

type Json = Record<string, unknown>;
const isObject = (value: unknown): value is Json =>
  typeof value === "object" && value !== null && !Array.isArray(value);
const SOURCES: ReadonlySet<unknown> = new Set<ActivitySource>(["parousia", "premid"]);

const isInfo = (value: unknown): value is ActivityInfo =>
  isObject(value) &&
  typeof value.id === "string" &&
  typeof value.name === "string" &&
  SOURCES.has(value.source) &&
  Array.isArray(value.hosts);

export function parseCatalog(value: unknown): Catalog {
  const sources: Record<string, string> = {};
  if (isObject(value) && isObject(value.sources)) {
    for (const [name, commit] of Object.entries(value.sources)) {
      if (typeof commit === "string") sources[name] = commit;
    }
  }
  const activities =
    isObject(value) && Array.isArray(value.activities) ? value.activities.filter(isInfo) : [];
  return { sources, activities };
}

/** The host index as a build writes it: `hosts` is host name (`www.youtube.com`, or `example.com` for a pattern's every subdomain) to the ids of the Activities for it. */
export function formatHosts(hosts: ReadonlyMap<string, readonly string[]>): string {
  return [...hosts]
    .sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0))
    .map(([host, ids]) => [host, ...ids].join("\t"))
    .join("\n");
}

/** The ids of the Activities for `hostname`, from its own line and each domain above it, in that order. */
export function hostIds(text: string, hostname: string): string[] {
  const ids = new Set<string>();
  const lines = `\n${text}\n`;
  for (const key of hostKeys(hostname)) {
    const at = lines.indexOf(`\n${key}\t`);
    if (at < 0) continue;
    const start = at + key.length + 2;
    for (const id of lines.slice(start, lines.indexOf("\n", start)).split("\t")) {
      if (id) ids.add(id);
    }
  }
  return [...ids];
}

/** The keys of a host index that can cover `hostname`: itself, then each parent domain. */
export function hostKeys(hostname: string): string[] {
  const labels = hostname.split(".");
  const keys = labels.map((_, i) => labels.slice(i).join("."));
  // A top-level domain alone covers nothing.
  return keys.length > 1 ? keys.slice(0, -1) : keys;
}

function parseScript(value: unknown): PageScript | null {
  if (!isObject(value) || typeof value.file !== "string") return null;
  const clientIds = Array.isArray(value.clientIds)
    ? value.clientIds.filter((id): id is string => typeof id === "string")
    : [];
  if (clientIds.length === 0) return null;
  const script: PageScript = { file: value.file, clientIds };
  if (isObject(value.iframe)) {
    script.iframe = {
      regExp: typeof value.iframe.regExp === "string" ? value.iframe.regExp : null,
    };
  }
  if (isObject(value.fixed)) {
    const fixed: Record<string, SettingValue> = {};
    for (const [id, setting] of Object.entries(value.fixed)) {
      if (
        typeof setting === "string" ||
        typeof setting === "number" ||
        typeof setting === "boolean"
      ) {
        fixed[id] = setting;
      }
    }
    script.fixed = fixed;
  }
  return script;
}

export function parseShard(value: unknown, id: string): ActivityManifest | null {
  return isObject(value) ? parseManifest(value[id]) : null;
}

export function parseManifest(value: unknown): ActivityManifest | null {
  if (!isObject(value) || !isInfo(value.info) || !isObject(value.match)) return null;
  const { patterns, regExp } = value.match;
  let match: ActivityMatch;
  if (Array.isArray(patterns) && patterns.every((pattern) => typeof pattern === "string")) {
    match = { patterns };
  } else if (typeof regExp === "string") {
    match = { regExp };
  } else {
    return null;
  }
  const manifest: ActivityManifest = { info: value.info, match };
  if (value.script !== undefined) {
    const script = parseScript(value.script);
    if (!script) return null;
    manifest.script = script;
  }
  return manifest;
}
