// Fragment API Node używany w testach — bez zależności `@types/node`.

declare module "node:fs" {
  export function mkdirSync(path: string, o?: { recursive?: boolean }): void;
  export function writeFileSync(path: string, data: Uint8Array | string): void;
  export function readFileSync(path: string): Buffer;
  export function readFileSync(path: string, encoding: "utf8"): string;
  export function copyFileSync(from: string, to: string): void;
  export function existsSync(path: string): boolean;
  export function rmSync(path: string, o?: { recursive?: boolean; force?: boolean }): void;
}

declare module "node:os" {
  export function tmpdir(): string;
}

declare module "node:path" {
  export function join(...parts: string[]): string;
}

declare module "node:zlib" {
  export function deflateSync(data: Uint8Array, o?: { level?: number }): Buffer;
}

declare const process: { pid: number; env: Record<string, string | undefined> };

interface Buffer extends Uint8Array {
  writeUInt32BE(v: number, at?: number): number;
  toString(encoding?: string): string;
}

declare const Buffer: {
  alloc(n: number): Buffer;
  from(s: string, encoding: string): Buffer;
  concat(parts: Uint8Array[]): Buffer;
};