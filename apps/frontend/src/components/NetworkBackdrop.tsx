/**
 * The second POM animation for the Pieces desktop: the network at work. The
 * POM mark the Chat opens with sits in the middle, breathing, with rings
 * pulsing out of it; machines are glowing nodes on a faint grid, drifting and
 * linked to their neighbours, and requests run along the links as bright
 * packets - most toward the mark, the answers back out - while the mark
 * flashes as each one lands. A dependency-free canvas that fills its parent,
 * behind the content (`pointer-events: none`). Under reduced motion it draws
 * one still frame; it pauses while the tab is hidden.
 */
import { useEffect, useRef } from "react";
import markOnDark from "../assets/pom-mark-dark.png";
import markOnLight from "../assets/pom-mark-light.png";
import { brandArt } from "../lib/brand";

type Node = { x: number; y: number; vx: number; vy: number; r: number; hue: number; ph: number };
type Packet = { from: number; to: number; t: number; speed: number; hue: number; answer: boolean };

const HUES = [282, 258, 214, 172];

/** `light`: the same data centre for the light theme - a pale floor, ink lines and the mark for light backgrounds. */
export function NetworkBackdrop({ className = "", light = false }: { className?: string; light?: boolean }) {
  const ref = useRef<HTMLCanvasElement>(null);

  useEffect(() => {
    const cv = ref.current;
    const ctx = cv?.getContext("2d");
    if (!cv || !ctx) return;
    const reduced = window.matchMedia?.("(prefers-reduced-motion: reduce)").matches === true;
    const DPR = Math.min(window.devicePixelRatio || 1, 2);
    const mark = new Image();
    mark.src = brandArt(light ? "light" : "dark") ?? (light ? markOnLight : markOnDark);

    let W = 1, H = 1;
    let nodes: Node[] = [];
    const packets: Packet[] = [];
    const flashes: { t: number }[] = [];
    // Index 0 is the hub: the POM mark in the middle.
    const seed = () => {
      const count = Math.round(Math.min(46, Math.max(18, (W * H) / 38000)));
      nodes = [{ x: W / 2, y: H / 2, vx: 0, vy: 0, r: 0, hue: 270, ph: 0 }];
      for (let i = 0; i < count; i += 1) {
        const a = Math.random() * Math.PI * 2;
        const d = (0.22 + Math.random() * 0.62) * Math.max(W, H) * 0.55;
        nodes.push({
          x: W / 2 + Math.cos(a) * d,
          y: H / 2 + Math.sin(a) * d * 0.7,
          vx: (Math.random() - 0.5) * 6,
          vy: (Math.random() - 0.5) * 6,
          r: 1.6 + Math.random() * 2.2,
          hue: HUES[i % HUES.length],
          ph: Math.random() * 6.28,
        });
      }
    };
    const resize = () => {
      const r = cv.getBoundingClientRect();
      W = Math.max(1, r.width);
      H = Math.max(1, r.height);
      cv.width = Math.round(W * DPR);
      cv.height = Math.round(H * DPR);
      seed();
      if (reduced) draw(0, 0);
    };
    const observer = typeof ResizeObserver !== "undefined" ? new ResizeObserver(resize) : null;

    /** Each node's nearest neighbours, and the hub for the closest ring. */
    const links = () => {
      const out: [number, number][] = [];
      const reach = Math.max(W, H) * 0.2;
      for (let i = 1; i < nodes.length; i += 1) {
        const near = nodes
          .map((n, j) => ({ j, d: Math.hypot(n.x - nodes[i].x, n.y - nodes[i].y) }))
          .filter(({ j, d }) => j !== i && j !== 0 && d < reach)
          .sort((a, b) => a.d - b.d)
          .slice(0, 2);
        for (const { j } of near) if (i < j) out.push([i, j]);
        if (Math.hypot(nodes[i].x - W / 2, nodes[i].y - H / 2) < Math.max(W, H) * 0.26) out.push([0, i]);
      }
      return out;
    };

    const send = (edges: [number, number][]) => {
      if (edges.length === 0) return;
      const [a, b] = edges[Math.floor(Math.random() * edges.length)];
      // Requests head to the hub; answers leave it.
      const toHub = a === 0 || b === 0;
      const outward = toHub && Math.random() < 0.4;
      const from = toHub ? (outward ? 0 : a === 0 ? b : a) : a;
      const to = toHub ? (outward ? (a === 0 ? b : a) : 0) : b;
      packets.push({ from, to, t: 0, speed: 0.35 + Math.random() * 0.5, hue: nodes[from === 0 ? to : from].hue, answer: outward });
    };

    const draw = (time: number, dt: number) => {
      ctx.setTransform(DPR, 0, 0, DPR, 0, 0);
      const bg = ctx.createRadialGradient(W / 2, H / 2, 0, W / 2, H / 2, Math.max(W, H) * 0.75);
      bg.addColorStop(0, light ? "#fbf9ff" : "#140b2e");
      bg.addColorStop(0.55, light ? "#f0ecfb" : "#090616");
      bg.addColorStop(1, light ? "#e3e2f3" : "#030209");
      ctx.fillStyle = bg;
      ctx.fillRect(0, 0, W, H);

      // A faint grid drifting slowly, the data centre floor.
      const cell = 46;
      const off = (time * 6) % cell;
      ctx.strokeStyle = light ? "rgba(90,70,200,0.07)" : "rgba(120,100,255,0.06)";
      ctx.lineWidth = 1;
      ctx.beginPath();
      for (let x = -off; x < W; x += cell) { ctx.moveTo(x, 0); ctx.lineTo(x, H); }
      for (let y = off - cell; y < H; y += cell) { ctx.moveTo(0, y); ctx.lineTo(W, y); }
      ctx.stroke();

      for (const n of nodes.slice(1)) {
        n.x += n.vx * dt;
        n.y += n.vy * dt;
        if (n.x < 0 || n.x > W) n.vx *= -1;
        if (n.y < 0 || n.y > H) n.vy *= -1;
      }
      const edges = links();
      // Light added to a dark floor glows; on a pale one it washes out, so it paints instead.
      ctx.globalCompositeOperation = light ? "source-over" : "lighter";
      for (const [a, b] of edges) {
        const hub = a === 0;
        ctx.strokeStyle = light ? (hub ? "rgba(120,70,220,0.22)" : "rgba(70,100,210,0.16)") : hub ? "rgba(170,110,255,0.16)" : "rgba(110,140,255,0.10)";
        ctx.lineWidth = hub ? 1.2 : 1;
        ctx.beginPath();
        ctx.moveTo(nodes[a].x, nodes[a].y);
        ctx.lineTo(nodes[b].x, nodes[b].y);
        ctx.stroke();
      }

      // Packets: a bright head with a short trail.
      if (!reduced && Math.random() < dt * 9) send(edges);
      for (let i = packets.length - 1; i >= 0; i -= 1) {
        const p = packets[i];
        p.t += p.speed * dt;
        if (p.t >= 1) {
          if (p.to === 0) flashes.push({ t: 0 });
          packets.splice(i, 1);
          continue;
        }
        const A = nodes[p.from], B = nodes[p.to];
        for (let k = 0; k < 6; k += 1) {
          const tt = Math.max(0, p.t - k * 0.018);
          const x = A.x + (B.x - A.x) * tt, y = A.y + (B.y - A.y) * tt;
          ctx.fillStyle = `hsla(${p.answer ? 172 : p.hue},95%,${(light ? 48 : 70) - k * 6}%,${0.9 - k * 0.15})`;
          ctx.beginPath();
          ctx.arc(x, y, 2.4 - k * 0.3, 0, Math.PI * 2);
          ctx.fill();
        }
      }

      for (const n of nodes.slice(1)) {
        const glow = 0.55 + 0.45 * Math.sin(time * 1.6 + n.ph);
        const g = ctx.createRadialGradient(n.x, n.y, 0, n.x, n.y, n.r * 7);
        g.addColorStop(0, `hsla(${n.hue},90%,${light ? 60 : 70}%,${(light ? 0.25 : 0.35) * glow})`);
        g.addColorStop(1, `hsla(${n.hue},90%,60%,0)`);
        ctx.fillStyle = g;
        ctx.fillRect(n.x - n.r * 7, n.y - n.r * 7, n.r * 14, n.r * 14);
        ctx.fillStyle = `hsla(${n.hue},90%,${light ? 50 : 80}%,${0.7 + 0.3 * glow})`;
        ctx.beginPath();
        ctx.arc(n.x, n.y, n.r, 0, Math.PI * 2);
        ctx.fill();
      }

      // The hub: rings pulsing out, a halo that flashes as requests land, the mark.
      const cx = W / 2, cy = H / 2;
      const size = Math.min(W, H) * 0.3;
      for (let k = 0; k < 3; k += 1) {
        const phase = ((time * 0.35 + k / 3) % 1);
        ctx.strokeStyle = `rgba(${light ? "120,80,230" : "160,110,255"},${(light ? 0.3 : 0.22) * (1 - phase)})`;
        ctx.lineWidth = 1.5;
        ctx.beginPath();
        ctx.ellipse(cx, cy, size * (0.45 + phase * 0.9), size * (0.45 + phase * 0.9) * 0.62, 0, 0, Math.PI * 2);
        ctx.stroke();
      }
      let flash = 0;
      for (let i = flashes.length - 1; i >= 0; i -= 1) {
        flashes[i].t += dt;
        flash = Math.max(flash, 1 - flashes[i].t / 0.6);
        if (flashes[i].t > 0.6) flashes.splice(i, 1);
      }
      const breathe = 0.85 + 0.15 * Math.sin(time * 1.2);
      const halo = ctx.createRadialGradient(cx, cy, 0, cx, cy, size * 0.9);
      halo.addColorStop(0, `rgba(150,80,255,${(light ? 0.12 : 0.22) * breathe + (light ? 0.1 : 0.18) * flash})`);
      halo.addColorStop(1, "rgba(80,90,255,0)");
      ctx.fillStyle = halo;
      ctx.fillRect(cx - size, cy - size, size * 2, size * 2);
      ctx.globalCompositeOperation = "source-over";
      if (mark.complete && mark.naturalWidth > 0) {
        const w = size * (0.98 + 0.02 * breathe);
        const h = (w * mark.naturalHeight) / mark.naturalWidth;
        ctx.globalAlpha = 0.9;
        ctx.drawImage(mark, cx - w / 2, cy - h / 2, w, h);
        ctx.globalAlpha = 1;
      }
    };

    resize();
    observer?.observe(cv);
    mark.onload = () => reduced && draw(0, 0);
    let frame = 0;
    let last: number | null = null;
    let start: number | null = null;
    const loop = (ms: number) => {
      if (start === null) start = ms;
      const dt = last === null ? 0 : Math.min(0.05, (ms - last) / 1000);
      last = ms;
      if (!document.hidden) draw((ms - start) / 1000, dt);
      frame = requestAnimationFrame(loop);
    };
    if (!reduced) frame = requestAnimationFrame(loop);
    return () => {
      cancelAnimationFrame(frame);
      observer?.disconnect();
    };
  }, [light]);

  return (
    <canvas
      ref={ref}
      aria-hidden="true"
      data-testid="network-backdrop"
      className={`pointer-events-none absolute inset-0 h-full w-full ${className}`}
    />
  );
}
