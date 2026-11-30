<script lang="ts">
  // The traffic of a running load test, drawn as it happens: requests
  // leave the users on the left for the server on the right. How many
  // there are follows the requests a second, how slowly they cross follows
  // the latency, and a failed one stops short, turns red and falls away.
  // Decoration over real figures: the numbers beside it say the same.
  import { onMount } from "svelte";

  interface Props {
    /** Requests a second, as last measured. */
    rps: number;
    /** The share of requests failing, from 0 to 1. */
    share: number;
    /** The median latency in ms: how long a request takes to cross. */
    latency: number;
    /** Users busy: how many lanes send. */
    vus: number;
    /** Slow and faint, for a test that has not started. */
    ambient?: boolean;
    height?: number;
  }

  let { rps, share, latency, vus, ambient = false, height = 88 }: Props = $props();

  const LANES = 6;
  const PAD = 14;
  const SIDE = 22;
  /** Where a failed request gives out, as a share of the way across. */
  const BREAK = 0.72;

  interface Particle {
    lane: number;
    age: number;
    life: number;
    bad: boolean;
  }

  let canvas: HTMLCanvasElement;
  /** What the loop reads; kept out of reactivity, so a new tick costs nothing. */
  let live = { rps: 0, share: 0, latency: 100, vus: 1, ambient: false };
  $effect(() => {
    live = { rps, share, latency, vus, ambient };
  });

  onMount(() => {
    const reduced = window.matchMedia("(prefers-reduced-motion: reduce)").matches;
    const context = canvas.getContext("2d");
    if (!context) return;
    const ctx = context;
    let width = 0;
    let ratio = 1;
    let particles: Particle[] = [];
    let owed = 0;
    let flash = 0;
    let last = performance.now();
    let frames = 0;
    let colors = { ok: "#4355b9", bad: "#ba1a1a", line: "#c6c5d1", soft: "#454650" };

    function readColors(): void {
      const style = getComputedStyle(canvas);
      const get = (name: string, fallback: string) =>
        style.getPropertyValue(name).trim() || fallback;
      colors = {
        ok: get("--primary", colors.ok),
        bad: get("--error", colors.bad),
        line: get("--outline-variant", colors.line),
        soft: get("--on-surface-variant", colors.soft),
      };
    }

    function resize(): void {
      width = canvas.clientWidth;
      ratio = window.devicePixelRatio || 1;
      canvas.width = Math.round(width * ratio);
      canvas.height = Math.round(height * ratio);
      ctx.setTransform(ratio, 0, 0, ratio, 0, 0);
    }

    const laneY = (lane: number) => PAD + ((height - 2 * PAD) * (lane + 0.5)) / LANES;
    const clamp = (n: number, low: number, high: number) => Math.min(high, Math.max(low, n));

    function spawn(): void {
      const open = clamp(Math.round(live.vus), 1, LANES);
      particles.push({
        lane: Math.floor(Math.random() * open),
        age: 0,
        // A slow server shows as a slow crossing.
        life: clamp(450 + live.latency * 2.2, 600, 2200) * (0.85 + Math.random() * 0.3),
        bad: !live.ambient && Math.random() < live.share,
      });
    }

    function draw(): void {
      ctx.clearRect(0, 0, width, height);
      const left = SIDE;
      const right = width - SIDE;
      const open = clamp(Math.round(live.vus), 1, LANES);
      ctx.lineWidth = 1;

      // The lanes, and a user at the start of each that sends.
      for (let lane = 0; lane < LANES; lane++) {
        const y = laneY(lane);
        ctx.globalAlpha = lane < open ? 0.55 : 0.2;
        ctx.strokeStyle = colors.line;
        ctx.beginPath();
        ctx.moveTo(left, y);
        ctx.lineTo(right, y);
        ctx.stroke();
        ctx.fillStyle = lane < open ? colors.ok : colors.line;
        ctx.globalAlpha = lane < open ? 0.9 : 0.5;
        ctx.beginPath();
        ctx.arc(left - 8, y, 3, 0, Math.PI * 2);
        ctx.fill();
      }

      // The server, which lights up as requests land on it.
      ctx.globalAlpha = 0.18 + flash * 0.5;
      ctx.fillStyle = colors.ok;
      ctx.beginPath();
      ctx.roundRect(right + 4 - flash * 2, PAD - 4, 6 + flash * 4, height - 2 * PAD + 8, 4);
      ctx.fill();

      for (const p of particles) {
        const t = p.age / p.life;
        const y = laneY(p.lane);
        const span = right - left;
        if (p.bad) {
          const reach = Math.min(t / BREAK, 1);
          const x = left + span * BREAK * reach ** 0.9;
          const fallen = t > BREAK ? (t - BREAK) / (1 - BREAK) : 0;
          ctx.globalAlpha = t > BREAK ? 1 - fallen : 0.95;
          ctx.fillStyle = colors.bad;
          ctx.strokeStyle = colors.bad;
          ctx.beginPath();
          ctx.arc(x, y + fallen * 18, 3 + fallen * 1.5, 0, Math.PI * 2);
          ctx.fill();
          if (t > BREAK) {
            ctx.globalAlpha = (1 - fallen) * 0.6;
            ctx.beginPath();
            ctx.arc(x, y, 3 + fallen * 12, 0, Math.PI * 2);
            ctx.stroke();
          }
        } else {
          const x = left + span * t ** 0.9;
          const tail = Math.min(x - left, 16);
          ctx.globalAlpha = 0.85 * Math.min(1, (1 - t) * 6);
          const trail = ctx.createLinearGradient(x - tail, 0, x, 0);
          trail.addColorStop(0, "transparent");
          trail.addColorStop(1, colors.ok);
          ctx.strokeStyle = trail;
          ctx.lineWidth = 2;
          ctx.beginPath();
          ctx.moveTo(x - tail, y);
          ctx.lineTo(x, y);
          ctx.stroke();
          ctx.lineWidth = 1;
          ctx.fillStyle = colors.ok;
          ctx.beginPath();
          ctx.arc(x, y, 2.4, 0, Math.PI * 2);
          ctx.fill();
        }
      }
      ctx.globalAlpha = 1;
    }

    function still(): void {
      // Reduced motion: one frame, requests spread over the lanes.
      particles = Array.from({ length: LANES * 3 }, (_, i) => ({
        lane: i % LANES,
        age: ((i * 37) % 100) * 0.009 * 1000,
        life: 1000,
        bad: !live.ambient && live.share > 0 && i % Math.max(2, Math.round(1 / live.share)) === 0,
      }));
      draw();
    }

    function frame(now: number): void {
      const dt = Math.min(now - last, 64);
      last = now;
      if (frames++ % 90 === 0) readColors();
      owed += ((live.ambient ? 2.5 : clamp(6 + Math.sqrt(live.rps) * 6, 0, 160)) * dt) / 1000;
      while (owed >= 1) {
        owed--;
        spawn();
      }
      flash = Math.max(0, flash - dt / 260);
      for (const p of particles) {
        const before = p.age / p.life;
        p.age += dt;
        if (!p.bad && before < 1 && p.age >= p.life) flash = Math.min(1, flash + 0.1);
      }
      particles = particles.filter((p) => p.age < p.life);
      draw();
      handle = requestAnimationFrame(frame);
    }

    let handle = 0;
    readColors();
    resize();
    const observer = new ResizeObserver(() => {
      resize();
      if (reduced) still();
    });
    observer.observe(canvas);
    if (reduced) still();
    else handle = requestAnimationFrame(frame);
    return () => {
      cancelAnimationFrame(handle);
      observer.disconnect();
    };
  });
</script>

<canvas bind:this={canvas} style:height="{height}px" aria-hidden="true"></canvas>

<style>
  canvas {
    display: block;
    width: 100%;
  }
</style>
