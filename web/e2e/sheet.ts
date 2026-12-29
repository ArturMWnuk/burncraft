// Sztuczna kamera do testów: rysuje obiekty projektu tak, jak widziałaby je kamera
// otworkowa nad stołem (obrót, pochylenie, wysokość), i oddaje obraz PNG.

import { Page } from "@playwright/test";
import { bc } from "./helpers";

export interface Pose {
  /** Rozmiar obrazu i ogniskowa, piksele. */
  size: [number, number];
  f: number;
  /** Punkt stołu pod kamerą (mm) i odległość. */
  at: [number, number];
  z: number;
  /** Obroty w stopniach: pochylenie wokół x, wokół y i obrót w płaszczyźnie. */
  tilt?: [number, number, number];
}

/** Odwzorowanie punktu stołu (mm, y w górę) na piksele obrazu. */
export function project(p: Pose, x: number, y: number): [number, number] {
  const [rx, ry, rz] = (p.tilt ?? [0, 0, 0]).map((a) => (a * Math.PI) / 180);
  let [a, b, c] = [x - p.at[0], -(y - p.at[1]), 0];
  [a, b] = [a * Math.cos(rz) - b * Math.sin(rz), a * Math.sin(rz) + b * Math.cos(rz)];
  [a, c] = [a * Math.cos(ry) + c * Math.sin(ry), -a * Math.sin(ry) + c * Math.cos(ry)];
  [b, c] = [b * Math.cos(rx) - c * Math.sin(rx), b * Math.sin(rx) + c * Math.cos(rx)];
  const d = c + p.z;
  return [p.size[0] / 2 + (p.f * a) / d, p.size[1] / 2 + (p.f * b) / d];
}

/** Zdjęcie projektu: figury zamknięte wypełnione, otwarte narysowane cienką linią. */
export async function photo(page: Page, pose: Pose): Promise<Buffer> {
  const src = `(b) => {
    const pose = ${JSON.stringify(pose)};
    const project = ${project.toString()};
    const c = document.createElement("canvas");
    [c.width, c.height] = pose.size;
    const g = c.getContext("2d");
    g.fillStyle = "#c9b79c";
    g.fillRect(0, 0, c.width, c.height);
    g.fillStyle = g.strokeStyle = "#2a2018";
    g.lineWidth = 3;
    for (const o of b.scene.objects) {
      const path = (closed) => {
        g.beginPath();
        o.polylines.forEach((p, i) => {
          if (o.closed[i] !== closed) return;
          for (let k = 0; k + 1 < p.length; k += 2) g[k ? "lineTo" : "moveTo"](...project(pose, p[k], p[k + 1]));
          if (closed) g.closePath();
        });
      };
      path(true);
      g.fill("evenodd");
      path(false);
      g.stroke();
    }
    return c.toDataURL("image/png").split(",")[1];
  }`;
  return Buffer.from(await bc<string>(page, src), "base64");
}
