/** Where the remote screen is drawn, and which point of it is under a finger. */

export interface Size {
  width: number;
  height: number;
}

export interface View {
  /** 1 fits the whole screen. */
  zoom: number;
  /** The remote point in the middle of the view, from 0 to 1. */
  x: number;
  y: number;
}

export const FIT: View = { zoom: 1, x: 0.5, y: 0.5 };
const MAX_ZOOM = 6;

const clamp = (v: number, low: number, high: number) => Math.min(high, Math.max(low, v));

/** Size of the whole remote screen in view points. */
export function drawn(view: View, box: Size, video: Size): Size {
  const scale = Math.min(box.width / video.width, box.height / video.height) * view.zoom;
  return { width: video.width * scale, height: video.height * scale };
}

/** Keeps the picture from leaving the view. */
export function settle(view: View, box: Size, video: Size): View {
  const size = drawn(view, box, video);
  const limit = (center: number, room: number, length: number) => {
    const half = room / length / 2;
    return half >= 0.5 ? 0.5 : clamp(center, half, 1 - half);
  };
  return {
    zoom: view.zoom,
    x: limit(view.x, box.width, size.width),
    y: limit(view.y, box.height, size.height),
  };
}

/** From a point in the view to a point on the remote screen. */
export function toRemote(view: View, box: Size, video: Size, x: number, y: number) {
  const size = drawn(view, box, video);
  return {
    x: clamp(view.x + (x - box.width / 2) / size.width, 0, 1),
    y: clamp(view.y + (y - box.height / 2) / size.height, 0, 1),
  };
}

export function toView(view: View, box: Size, video: Size, x: number, y: number) {
  const size = drawn(view, box, video);
  return {
    x: box.width / 2 + (x - view.x) * size.width,
    y: box.height / 2 + (y - view.y) * size.height,
  };
}

/** Zooms so that the remote point under the fingers stays there. */
export function zoomAt(view: View, box: Size, video: Size, factor: number, x: number, y: number) {
  const zoom = clamp(view.zoom * factor, 1, MAX_ZOOM);
  const point = toRemote(view, box, video, x, y);
  const size = drawn({ ...view, zoom }, box, video);
  const next = {
    zoom,
    x: point.x - (x - box.width / 2) / size.width,
    y: point.y - (y - box.height / 2) / size.height,
  };
  return settle(next, box, video);
}

/** Moves the view just enough to keep the pointer away from its edges. */
export function follow(view: View, box: Size, video: Size, x: number, y: number): View {
  const at = toView(view, box, video, x, y);
  const size = drawn(view, box, video);
  const margin = Math.min(60, box.width / 4, box.height / 4);
  const dx = at.x - clamp(at.x, margin, box.width - margin);
  const dy = at.y - clamp(at.y, margin, box.height - margin);
  if (dx === 0 && dy === 0) return view;
  return settle({ ...view, x: view.x + dx / size.width, y: view.y + dy / size.height }, box, video);
}
