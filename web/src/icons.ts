// Ikony interfejsu: własne rysunki SVG (siatka 24 × 24, linia 1,8), kolor z tekstu.
// Każdy przycisk z ikoną ma podpowiedź (`title`, `aria-label`) — ikona jest ozdobą.

const P: Record<string, string> = {
  // plik
  new: "M6 3h8l4 4v14H6zM14 3v4h4M12 11v6M9 14h6",
  open: "M3 6h6l2 2h10v3M3 6v13h15l3-8H6l-3 8",
  import: "M12 3v11M8 10l4 4 4-4M4 16v4h16v-4",
  save: "M4 4h13l3 3v13H4zM8 4v5h7V4M8 20v-6h8v6",
  save_as: "M11 20H4V4h13l3 3v3M8 4v5h7V4M14 20l1-4 6-6 3 3-6 6z",
  export: "M12 15V4M8 8l4-4 4 4M4 14v6h16v-6",
  gcode: "M8 6l-5 6 5 6M16 6l5 6-5 6M14 4l-4 16",
  trace: "M4 18C6 6 13 20 20 6M2.500 16.500h3v3h-3zM18.500 4.500h3v3h-3z",
  text: "M5 7V4h14v3M12 4v16M9 20h6",
  camera: "M3 7h4l2-3h6l2 3h4v13H3zM12 9.500a3.750 3.750 0 1 0 0.001 0z",
  overlay: "M3 4h18v16H3zM3 16l5-5 4 4 3-3 6 6M15.500 7a1.500 1.500 0 1 0 0.001 0z",
  pnc: "M3 3v5M3 3h5M21 21v-5M21 21h-5M8 9l9 2-2 6-9-2zM19 3v4M17 5h4M5 17v4M3 19h4",
  rotary: "M6 6c-1.700 0-3 2.700-3 6s1.300 6 3 6 3-2.700 3-6-1.300-6-3-6zM6 6h10M6 18h10M16 6c1.700 0 3 2.700 3 6s-1.300 6-3 6M12 1.500a5 3 0 0 1 5 2M17 1v2.700h-2.700",
  stock: "M3 6l14-2 4 13-14 3zM10 10l3-.500 1 3-3 .500z",
  library: "M4 4h7v7H4zM13 4h7v7h-7zM4 13h7v7H4zM16.500 13l3.500 7h-7z",
  code: "M4 4h6v6H4zM14 4h6v6h-6zM4 14h6v6H4zM14 14h2v2h-2zM18 14h2v2h-2zM14 18h2v2h-2zM18 18h2v2h-2z",
  data: "M4 5h16v14H4zM4 10h16M4 14.500h16M10 10v9",
  fonts: "M3 19L8.500 5l5.500 14M5 14h7M16 13.500c1-2 5-2 5 .5v5M21 15.500c-6-.5-6 3.500-3 3.500 2 0 3-1.500 3-3",
  images: "M4 5h16v14H4zM8 9h.1M4 16l5-5 4 4 2-2 5 4",
  materials: "M4 5h4v14H4zM10 5h4v14h-4zM16 6l3.500-1 3 13.500-3.500 1z",
  mattest: "M4 4h4v4H4zM10 4h4v4h-4zM16 4h4v4h-4zM4 10h4v4H4zM10 10h4v4h-4zM16 10h4v4h-4zM4 16h4v4H4zM10 16h4v4h-4zM16 16h4v4h-4z",
  pcb: "M4 4h16v16H4zM8 8h.1M16 16h.1M8 9.500V13l3 3h3.500M11 8h5v4.500",
  // edycja
  undo: "M4 9h10a5 5 0 0 1 0 10H9M4 9l4-4M4 9l4 4",
  redo: "M20 9H10a5 5 0 0 0 0 10h5M20 9l-4-4M20 9l-4 4",
  delete: "M4 7h16M9 7V4h6v3M6 7l1 13h10l1-13M10 11v5M14 11v5",
  // widok
  zoom_page: "M4 9V4h5M20 9V4h-5M4 15v5h5M20 15v5h-5",
  zoom_selection: "M4 8V4h4M20 8V4h-4M4 16v4h4M20 16v4h-4M9 9h6v6H9z",
  zoom_100: "M5 8l2-1v10M17 7v10l2-1M12 9.5v.1M12 14.5v.1",
  zoom_in: "M10.5 4a6.5 6.5 0 1 0 0 13 6.5 6.5 0 0 0 0-13zM15.5 15.5L21 21M10.5 7.5v6M7.5 10.5h6",
  zoom_out: "M10.5 4a6.5 6.5 0 1 0 0 13 6.5 6.5 0 0 0 0-13zM15.5 15.5L21 21M7.5 10.5h6",
  preview: "M4 5h16v14H4zM10 9l5 3-5 3z",
  settings: "M4 7h9M17 7h3M4 17h3M11 17h9M15 5v4M9 15v4",
  shortcuts: "M3 6h18v12H3zM7 10h.1M11 10h.1M15 10h.1M8 14h8",
  // narzędzia
  select: "M6 3l12 9-5.5 1L16 20l-3 1-3-7-4 4z",
  line: "M5 19L19 5M3 17h4v4H3zM17 3h4v4h-4z",
  node: "M4 18C6 8 12 6 20 6M2 16h4v4H2zM10 7h4v4h-4zM18 4h4v4h-4z",
  lasso: "M12 4c5 0 9 2.5 9 6s-4 6-9 6-9-2.500-9-6 4-6 9-6zM7 15c-2 1-2 4 1 4s3 2 1 3",
  trim: "M6 4l12 13M18 4L6 17M6 16a2.500 2.500 0 1 0 .1 0M18 16a2.500 2.500 0 1 0 .1 0",
  eraser: "M9 20h11M4 14l9-9 7 7-8 8H8zM8.500 9.500l7 7",
  rotate2: "M20 12a8 8 0 1 1-3-6.200M17 2v4h-4M12 12h.1",
  scale2: "M4 20h7v-7H4zM13 11l7-7M14 4h6v6",
  warp: "M4 5c5 2 11 2 16 0-2 5-2 9 0 14-5-2-11-2-16 0 2-5 2-9 0-14zM12 6.500v11M5.500 12h13",
  rect: "M4 6h16v12H4z",
  ellipse: "M12 5c5 0 9 3 9 7s-4 7-9 7-9-3-9-7 4-7 9-7z",
  polygon: "M12 3l9 6.500L17.500 20h-11L3 9.500z",
  star: "M12 3l2.700 6 6.300.600-4.800 4.200 1.500 6.200L12 16.700 6.300 20l1.500-6.200L3 9.600 9.300 9z",
  // operacje logiczne
  union: "M4 4h11v5h5v11H9v-5H4z",
  difference: "M15 4H4v11h5V9h6zM9 15v5h11V9h-5",
  intersection: "M4 4h11v11H4zM9 9h11v11H9zM10 14l4-4M12 15l3-3",
  xor: "M4 4h11v5H9v6H4zM15 9h5v11H9v-5h6z",
  cut: "M4 4h11v11H4zM9 9h11v11H9z",
  group: "M3 3h4v4H3zM17 3h4v4h-4zM3 17h4v4H3zM17 17h4v4h-4zM7 5h10M7 19h10M5 7v10M19 7v10",
  ungroup: "M3 3h8v8H3zM13 13h8v8h-8zM15 5h4M17 3v4",
  convert: "M4 18C8 4 16 4 20 18M2 16h4v4H2zM18 16h4v4h-4zM10 5.500h4v4h-4z",
  break: "M4 12h5M15 12h5M10 7l1.500 2M14 17l-1.500-2M12 5v3M12 16v3",
  close: "M18 7a8 8 0 1 0 2 7M15 7h5V2",
  join: "M3 12h6M15 12h6M9 9.500h6v5H9z",
  // wyrównanie
  align_left: "M4 3v18M7 6h12v4H7zM7 14h7v4H7z",
  align_hcenter: "M12 3v3M12 10v4M12 18v3M5 6h14v4H5zM8 14h8v4H8z",
  align_right: "M20 3v18M5 6h12v4H5zM10 14h7v4h-7z",
  align_top: "M3 4h18M6 7v12h4V7zM14 7v7h4V7z",
  align_vcenter: "M3 12h3M10 12h4M18 12h3M6 5v14h4V5zM14 8v8h4V8z",
  align_bottom: "M3 20h18M6 5v12h4V5zM14 10v7h4v-7z",
  dist_h: "M4 4v16M20 4v16M9 8h6v8H9z",
  dist_v: "M4 4h16M4 20h16M8 9h8v6H8z",
  align_laser: "M12 5a7 7 0 1 0 0 14 7 7 0 0 0 0-14zM12 2v6M12 16v6M2 12h6M16 12h6",
  // węzły
  node_delete: "M4 18C8 6 14 6 20 6M9 9l6 6M15 9l-6 6",
  node_smooth: "M3 18C7 6 17 6 21 18M6 7h12M10 5h4v4h-4z",
  node_corner: "M4 19L12 6l8 13M10 4h4v4h-4z",
  node_break: "M3 17l6-7M15 10l6 7M7 7h4v4H7zM13 7h4v4h-4z",
  node_join: "M3 17l7-8M21 17l-7-8M10 6h4v4h-4z",
  node_align_y: "M3 12h18M5 10h4v4H5zM15 10h4v4h-4z",
  node_align_x: "M12 3v18M10 5h4v4h-4zM10 15h4v4h-4z",
  // panele
  eye: "M2 12c3-5 6-7 10-7s7 2 10 7c-3 5-6 7-10 7s-7-2-10-7zM12 9a3 3 0 1 0 .1 0",
  eye_off: "M4 4l16 16M9 5.500c5-1.500 9 1 13 6.500-1 1.500-2 2.800-3.200 3.900M6 7.500C4.500 8.700 3.200 10.200 2 12c4 6 9 8.500 14.500 6",
  lock: "M6 11h12v9H6zM8 11V8a4 4 0 0 1 8 0v3",
  unlock: "M6 11h12v9H6zM8 11V7a4 4 0 0 1 7.500-2",
  front: "M5 4h14M12 20V8M7 13l5-5 5 5",
  forward: "M12 19V6M7 11l5-5 5 5",
  backward: "M12 5v13M7 13l5 5 5-5",
  back: "M5 20h14M12 4v12M7 11l5 5 5-5",
  tune: "M4 8h10M18 8h2M4 16h2M10 16h10M16 6v4M8 14v4",
  x: "M6 6l12 12M18 6L6 18",
  warning: "M12 4L2.500 20h19zM12 10v5M12 17.500v.1",
  // laser
  start: "M7 4l13 8-13 8z",
  pause: "M8 5v14M16 5v14",
  stop: "M6 6h12v12H6z",
  frame: "M4 8V4h4M16 4h4v4M20 16v4h-4M8 20H4v-4M8 12h8M13 9l3 3-3 3",
  home: "M3 12l9-8 9 8M6 10v10h12V10",
  origin: "M12 3v18M3 12h18M12 8a4 4 0 1 0 .1 0",
  go_origin: "M4 4l8 8M12 6v6H6M14 14h6v6h-6z",
  files: "M7 3h7l5 5v13H7zM14 3v5h5M10 13h6M10 17h6",
  up: "M12 19V6M6 12l6-6 6 6",
  down: "M12 5v13M6 12l6 6 6-6",
  left: "M19 12H6M12 6l-6 6 6 6",
  right: "M5 12h13M12 6l6 6-6 6",
  // okno plików
  folder: "M3 6h6l2 2h10v11H3z",
  file: "M6 3h8l4 4v14H6zM14 3v4h4",
  recent: "M12 4a8 8 0 1 0 .1 0M12 8v4l3 2",
  desktop: "M3 5h18v11H3zM9 20h6M12 16v4",
  downloads: "M12 3v11M8 10l4 4 4-4M4 20h16",
  drive: "M3 13l3-8h12l3 8v6H3zM3 13h18M17 16h.1",
  project: "M12 3l9 5-9 5-9-5zM3 12l9 5 9-5M3 16l9 5 9-5",
  machine: "M4 20h16M6 20V5h12v3M18 8v3M16.500 11h3l-1.500 4z",
  history: "M4 12a8 8 0 1 0 3-6.200M4 4v4h4M12 8v4l3 2",
};

export type IconName = string;

/** Ikona jako element SVG; nieznana nazwa to błąd programisty. */
export function icon(name: IconName): SVGSVGElement {
  const d = P[name];
  if (!d) throw new Error(`brak ikony ${name}`);
  const ns = "http://www.w3.org/2000/svg";
  const svg = document.createElementNS(ns, "svg");
  svg.setAttribute("class", `icon i-${name}`);
  svg.setAttribute("viewBox", "0 0 24 24");
  svg.setAttribute("aria-hidden", "true");
  const p = document.createElementNS(ns, "path");
  p.setAttribute("d", d);
  svg.append(p);
  return svg;
}
