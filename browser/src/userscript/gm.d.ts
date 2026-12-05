// The userscript-manager APIs granted in build.ts's metadata block.
// Supported by Tampermonkey, Violentmonkey, and ScriptCat.
declare function GM_registerMenuCommand(
  caption: string,
  onClick: () => void,
  options?: { id?: string },
): unknown;
declare function GM_getValue(key: string, fallback?: unknown): unknown;
declare function GM_setValue(key: string, value: unknown): void;
declare const USERSCRIPT_VERSION: string;
