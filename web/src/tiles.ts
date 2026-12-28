// Obrazy na obszarze roboczym (REQ-01-024, ADR 0017 §7): kafelki 512 × 512 px
// potrzebnego poziomu piramidy z `gui.image_tile` w teksturach z limitem. Korekty,
// lustro i maska działają na GPU, więc zmiana ustawień nie pobiera kafelków na nowo.

import type { Scene, SceneImage } from "./scene";
import type { View } from "./view";

const TILE = 512;
/** Limit tekstur: 256 × 512 × 512 B = 64 MB. */
const MAX_TILES = 256;
const PARALLEL = 4;

const VS = `#version 300 es
in vec4 a_v;
out vec2 v_uv;
void main() {
  v_uv = a_v.zw;
  gl_Position = vec4(a_v.xy, 0.0, 1.0);
}`;

const FS = `#version 300 es
precision highp float;
uniform sampler2D u_tile;
uniform sampler2D u_lut;
in vec2 v_uv;
out vec4 o;
void main() {
  float g = texture(u_tile, v_uv).r;
  float t = texture(u_lut, vec2((g * 255.0 + 0.5) / 256.0, 0.5)).r;
  o = vec4(t, t, t, 1.0);
}`;

interface Tile {
  tex: WebGLTexture;
  w: number;
  h: number;
  /** Numer klatki, w której kafelek był potrzebny. */
  used: number;
}

interface Want {
  key: string;
  source: string;
  level: number;
  x: number;
  y: number;
}

const bytes = (b64: string) => Uint8Array.from(atob(b64), (c) => c.charCodeAt(0));

export class ImageTiles {
  private prog: WebGLProgram;
  private vao: WebGLVertexArrayObject;
  private buf: WebGLBuffer;
  private tiles = new Map<string, Tile>();
  private luts = new Map<string, WebGLTexture>();
  private wanted: Want[] = [];
  private loading = new Set<string>();
  /** Kafelki z błędem: ponowna próba dopiero po zmianie sceny. */
  private failed = new Set<string>();
  private frame = 0;

  constructor(private gl: WebGL2RenderingContext, private call: <T>(method: string, params: unknown) => Promise<T>, private redraw: () => void,
    link: (gl: WebGL2RenderingContext, vs: string, fs: string, attrs: string[]) => WebGLProgram) {
    this.prog = link(gl, VS, FS, ["a_v"]);
    gl.useProgram(this.prog);
    gl.uniform1i(gl.getUniformLocation(this.prog, "u_tile"), 0);
    gl.uniform1i(gl.getUniformLocation(this.prog, "u_lut"), 1);
    this.vao = gl.createVertexArray()!;
    this.buf = gl.createBuffer()!;
    gl.bindVertexArray(this.vao);
    gl.bindBuffer(gl.ARRAY_BUFFER, this.buf);
    gl.enableVertexAttribArray(0);
    gl.vertexAttribPointer(0, 4, gl.FLOAT, false, 0, 0);
    gl.bindVertexArray(null);
  }

  /** Kafelki potrzebne do bieżącego widoku, których jeszcze nie ma. */
  pending(): number {
    return this.wanted.length + this.loading.size;
  }

  count(): number {
    return this.tiles.size;
  }

  sceneChanged() {
    this.failed.clear();
  }

  draw(view: View, scene: Scene, moving: Set<number>, offset: [number, number]) {
    this.frame++;
    this.wanted = [];
    const shown = new Map(scene.layers.map((l) => [l.index, l.show]));
    const gl = this.gl;
    let ready = false;
    for (const o of scene.objects) {
      if (!o.visible) continue;
      for (const im of o.images ?? []) {
        if (shown.get(im.layer) === false) continue;
        if (!ready) {
          ready = true;
          gl.useProgram(this.prog);
          gl.bindVertexArray(this.vao);
          gl.bindBuffer(gl.ARRAY_BUFFER, this.buf);
          gl.disable(gl.BLEND);
        }
        this.image(view, im, moving.has(o.id) ? offset : [0, 0]);
      }
    }
    if (ready) {
      gl.enable(gl.BLEND);
      gl.activeTexture(gl.TEXTURE0);
      gl.bindVertexArray(null);
    }
    this.evict();
    this.pump();
  }

  private image(view: View, im: SceneImage, off: [number, number]) {
    const gl = this.gl;
    const [a, b, c, d, e, f] = im.matrix;
    const [cx, cy, cw, ch] = im.crop;
    const kx = (2 * view.scale) / view.width;
    const ky = (2 * view.scale) / view.height;
    // układ lokalny (mm) → współrzędne przycinania; liczone tu, bo float32 GPU nie
    // wystarcza przy dużym powiększeniu
    const clip = (lx: number, ly: number): [number, number] => [
      (a * lx + c * ly + e + off[0] - view.cx) * kx, (b * lx + d * ly + f + off[1] - view.cy) * ky];
    const local = (px: number, py: number): [number, number] => {
      const u = ((px - cx) / cw) * im.w;
      const v = ((py - cy) / ch) * im.h;
      return [im.mirror[0] ? im.w - u : u, im.mirror[1] ? v : im.h - v];
    };
    const outside = (q: [number, number][]) => [0, 1].some((i) => q.every((p) => p[i] < -1) || q.every((p) => p[i] > 1));
    const quad = (x0: number, y0: number, x1: number, y1: number) => [[x0, y0], [x1, y0], [x0, y1], [x1, y1]].map(([x, y]) => clip(...local(x, y)));
    if (outside(quad(cx, cy, cx + cw, cy + ch))) return;
    if (im.mask) this.stencil(im.mask, clip);
    gl.activeTexture(gl.TEXTURE1);
    gl.bindTexture(gl.TEXTURE_2D, this.lut(im.lut));
    gl.activeTexture(gl.TEXTURE0);
    // piksele ekranu na piksel oryginału
    const dpr = window.devicePixelRatio || 1;
    const k = Math.max((Math.hypot(a, b) * im.w) / cw, (Math.hypot(c, d) * im.h) / ch) * view.scale * dpr;
    const last = im.levels - 1;
    const level = Math.min(last, Math.max(0, Math.floor(Math.log2(1 / k) + 0.01)));
    // najmniejszy poziom to jeden kafelek: tło, zanim przyjdą dokładne
    for (const l of level === last ? [last] : [last, level]) {
      const span = TILE * 2 ** l;
      for (let ty = Math.floor(cy / span); ty * span < cy + ch; ty++) {
        for (let tx = Math.floor(cx / span); tx * span < cx + cw; tx++) {
          const box: [number, number, number, number] = [Math.max(cx, tx * span), Math.max(cy, ty * span), Math.min(cx + cw, (tx + 1) * span), Math.min(cy + ch, (ty + 1) * span)];
          const q = quad(...box);
          if (outside(q)) continue;
          const key = `${im.source}/${l}/${tx}/${ty}`;
          const tile = this.tiles.get(key);
          if (!tile) {
            if (!this.loading.has(key) && !this.failed.has(key)) this.wanted.push({ key, source: im.source, level: l, x: tx, y: ty });
            continue;
          }
          tile.used = this.frame;
          const u = (x: number) => (x - tx * span) / (tile.w * 2 ** l);
          const v = (y: number) => (y - ty * span) / (tile.h * 2 ** l);
          const [x0, y0, x1, y1] = box;
          gl.bindTexture(gl.TEXTURE_2D, tile.tex);
          gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([
            ...q[0], u(x0), v(y0), ...q[1], u(x1), v(y0), ...q[2], u(x0), v(y1), ...q[3], u(x1), v(y1)]), gl.STREAM_DRAW);
          gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4);
        }
      }
    }
    if (im.mask) gl.disable(gl.STENCIL_TEST);
  }

  /** Maska w buforze szablonu: reguła parzysto-nieparzysta przez odwracanie bitu. */
  private stencil(m: NonNullable<SceneImage["mask"]>, clip: (x: number, y: number) => [number, number]) {
    const gl = this.gl;
    gl.enable(gl.STENCIL_TEST);
    gl.clearStencil(0);
    gl.clear(gl.STENCIL_BUFFER_BIT);
    gl.colorMask(false, false, false, false);
    gl.stencilMask(1);
    gl.stencilFunc(gl.ALWAYS, 0, 1);
    gl.stencilOp(gl.INVERT, gl.INVERT, gl.INVERT);
    for (const p of m.polygons) {
      const v = new Float32Array(p.length * 2);
      for (let i = 0; i < p.length; i += 2) v.set(clip(p[i], p[i + 1]), i * 2);
      gl.bufferData(gl.ARRAY_BUFFER, v, gl.STREAM_DRAW);
      gl.drawArrays(gl.TRIANGLE_FAN, 0, p.length / 2);
    }
    gl.colorMask(true, true, true, true);
    gl.stencilOp(gl.KEEP, gl.KEEP, gl.KEEP);
    gl.stencilFunc(gl.EQUAL, m.invert ? 0 : 1, 1);
  }

  private texture(w: number, h: number, data: Uint8Array, mag: number): WebGLTexture {
    const gl = this.gl;
    const tex = gl.createTexture()!;
    gl.bindTexture(gl.TEXTURE_2D, tex);
    gl.pixelStorei(gl.UNPACK_ALIGNMENT, 1);
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.R8, w, h, 0, gl.RED, gl.UNSIGNED_BYTE, data);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, mag === gl.NEAREST && h === 1 ? gl.NEAREST : gl.LINEAR);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, mag);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
    return tex;
  }

  private lut(b64: string): WebGLTexture {
    let t = this.luts.get(b64);
    if (!t) {
      if (this.luts.size >= 64) {
        const [k, old] = this.luts.entries().next().value!;
        this.gl.deleteTexture(old);
        this.luts.delete(k);
      }
      t = this.texture(256, 1, bytes(b64), this.gl.NEAREST);
      this.luts.set(b64, t);
    }
    return t;
  }

  private evict() {
    if (this.tiles.size <= MAX_TILES) return;
    const old = [...this.tiles].sort((p, q) => p[1].used - q[1].used);
    for (const [k, t] of old.slice(0, this.tiles.size - MAX_TILES)) {
      this.gl.deleteTexture(t.tex);
      this.tiles.delete(k);
    }
  }

  private pump() {
    while (this.loading.size < PARALLEL && this.wanted.length) {
      const w = this.wanted.shift()!;
      this.loading.add(w.key);
      this.call<{ w: number; h: number; data: string }>("gui.image_tile", { source: w.source, level: w.level, x: w.x, y: w.y })
        .then((r) => {
          this.tiles.set(w.key, { tex: this.texture(r.w, r.h, bytes(r.data), this.gl.NEAREST), w: r.w, h: r.h, used: this.frame });
        })
        .catch(() => this.failed.add(w.key))
        .finally(() => {
          this.loading.delete(w.key);
          this.pump();
          this.redraw();
        });
    }
  }
}