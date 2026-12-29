// Obraz stołu z kamery pod projektem (REQ-03-005, ADR 0022 §7). Scena podaje numer wersji,
// obszar i krycie; sam obraz jest pobierany raz po zmianie numeru.

import type { CameraOverlay } from "./scene";
import type { View } from "./view";

const VS = `#version 300 es
in vec4 a_v;
out vec2 v_uv;
void main() {
  v_uv = a_v.zw;
  gl_Position = vec4(a_v.xy, 0.0, 1.0);
}`;

const FS = `#version 300 es
precision highp float;
uniform sampler2D u_image;
uniform float u_opacity;
in vec2 v_uv;
out vec4 o;
void main() {
  vec4 c = texture(u_image, v_uv);
  o = vec4(c.rgb, c.a * u_opacity);
}`;

export class BedImage {
  private prog: WebGLProgram;
  private vao: WebGLVertexArrayObject;
  private buf: WebGLBuffer;
  private opacity: WebGLUniformLocation;
  private tex: WebGLTexture | null = null;
  /** Wersja w teksturze i wersja właśnie pobierana. */
  version: number | null = null;
  private loading: number | null = null;

  constructor(private gl: WebGL2RenderingContext, private call: <T>(method: string, params: unknown) => Promise<T>, private redraw: () => void,
    link: (gl: WebGL2RenderingContext, vs: string, fs: string, attrs: string[]) => WebGLProgram) {
    this.prog = link(gl, VS, FS, ["a_v"]);
    this.opacity = gl.getUniformLocation(this.prog, "u_opacity")!;
    gl.useProgram(this.prog);
    gl.uniform1i(gl.getUniformLocation(this.prog, "u_image"), 0);
    this.vao = gl.createVertexArray()!;
    this.buf = gl.createBuffer()!;
    gl.bindVertexArray(this.vao);
    gl.bindBuffer(gl.ARRAY_BUFFER, this.buf);
    gl.enableVertexAttribArray(0);
    gl.vertexAttribPointer(0, 4, gl.FLOAT, false, 0, 0);
    gl.bindVertexArray(null);
  }

  draw(view: View, o: CameraOverlay | null | undefined) {
    const gl = this.gl;
    if (!o) {
      if (this.tex) gl.deleteTexture(this.tex);
      this.tex = this.version = null;
      return;
    }
    if (!o.visible) return;
    if (o.version !== this.version) void this.load(o.version);
    // do czasu pobrania nowego obrazu zostaje poprzedni
    if (!this.tex) return;
    const [x0, y0, x1, y1] = o.bbox;
    const x = (v: number) => ((v - view.cx) * 2 * view.scale) / view.width;
    const y = (v: number) => ((v - view.cy) * 2 * view.scale) / view.height;
    gl.useProgram(this.prog);
    gl.bindVertexArray(this.vao);
    gl.bindBuffer(gl.ARRAY_BUFFER, this.buf);
    gl.activeTexture(gl.TEXTURE0);
    gl.bindTexture(gl.TEXTURE_2D, this.tex);
    gl.uniform1f(this.opacity, o.opacity);
    // pierwszy wiersz obrazu to górna krawędź stołu
    gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([
      x(x0), y(y0), 0, 1, x(x1), y(y0), 1, 1, x(x0), y(y1), 0, 0, x(x1), y(y1), 1, 0]), gl.STREAM_DRAW);
    gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4);
  }

  private async load(version: number) {
    if (this.loading === version) return;
    this.loading = version;
    try {
      const r = await this.call<{ version: number; png: string } | null>("gui.camera_overlay", {});
      if (!r || this.loading !== version) return;
      const blob = new Blob([Uint8Array.from(atob(r.png), (c) => c.charCodeAt(0))], { type: "image/png" });
      const img = await createImageBitmap(blob, { premultiplyAlpha: "none", colorSpaceConversion: "none" });
      if (this.loading !== version) return;
      const gl = this.gl;
      this.tex ??= gl.createTexture()!;
      gl.activeTexture(gl.TEXTURE0);
      gl.bindTexture(gl.TEXTURE_2D, this.tex);
      gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, img);
      gl.generateMipmap(gl.TEXTURE_2D);
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR_MIPMAP_LINEAR);
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.LINEAR);
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
      img.close();
      this.version = version;
      this.redraw();
    } catch {
      // następna klatka spróbuje jeszcze raz
    } finally {
      if (this.loading === version) this.loading = null;
    }
  }
}
