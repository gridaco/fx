type Phase = "opening" | "reference" | "layers" | "assemble" | "playback";

/**
 * The page's opening scene. Native scroll is the only timeline: the camera backs out of a moving
 * world until it is one picture, then the picture is taken apart into layers and put back together.
 * A separate clock pans the world, keeping only each layer's phase within its tile.
 */
export class LandingWorldController {
  /** How much of the scroll the opening takes; the rest is the picture's story. */
  static readonly opening = 1 / 3;
  /** Layers in front of the sky open smaller, sitting on the ground, which leaves sky above them. */
  static readonly groundFit = 0.7;

  private static readonly variables = [
    ["open", "--world-open"],
    ["heroOpacity", "--world-hero-opacity"],
    ["introOpacity", "--world-intro-opacity"],
    ["breakout", "--world-breakout"],
    ["layersReveal", "--world-layer-reveal"],
    ["scene", "--world-scene"],
    ["referenceOpacity", "--world-reference-opacity"],
    ["guideOpacity", "--world-guide-opacity"],
    ["resultOpacity", "--world-result-opacity"],
  ] as const;

  static progress(top: number, trackHeight: number, stageHeight: number) {
    const distance = trackHeight - stageHeight;
    if (!Number.isFinite(top) || !Number.isFinite(distance) || trackHeight <= 0 || stageHeight <= 0 || distance <= 0) return 0;
    return this.clamp(-top / distance);
  }

  static evaluate(progress: number) {
    const total = this.clamp(progress);
    const open = 1 - this.ease(total, 0.015, this.opening);
    const position = this.clamp((total - this.opening) / (1 - this.opening));
    const phase: Phase = total < this.opening ? "opening"
      : position < 0.12 ? "reference"
      : position < 0.42 ? "layers"
      : position < 0.78 ? "assemble" : "playback";
    return {
      phase,
      /** The world is in one piece, so it moves and answers to the hand. */
      whole: open === 1 || phase === "playback",
      open,
      heroOpacity: this.ease(open, 0.55, 0.95),
      introOpacity: 1 - this.ease(open, 0, 0.3),
      breakout: this.ease(position, 0.12, 0.28) * (1 - this.ease(position, 0.42, 0.6)),
      layersReveal: this.ease(position, 0.1, 0.24),
      scene: this.ease(position, 0.56, 0.78),
      referenceOpacity: 1 - this.ease(position, 0.35, 0.5),
      guideOpacity: (1 - this.ease(open, 0, 0.3)) * (1 - this.ease(position, 0.54, 0.68)),
      resultOpacity: this.ease(position, 0.78, 0.86),
    };
  }

  /** Base camera travel in CSS pixels, before each layer's depth multiplier. */
  static playbackPosition(elapsedMs: number) {
    if (!Number.isFinite(elapsedMs) || elapsedMs <= 0) return 0;
    return (elapsedMs / 1000) * 27;
  }

  /** Signed camera movement wraps seamlessly in either direction. */
  static panPhase(phase: number, distance: number, tileWidth: number) {
    const current = Number.isFinite(phase) ? phase - Math.floor(phase) : 0;
    if (!Number.isFinite(distance) || !Number.isFinite(tileWidth) || tileWidth <= 0) return current;
    const next = current + distance / tileWidth;
    return next - Math.floor(next);
  }

  /**
   * As the camera backs out, every layer returns to where the picture has it, by the shorter way.
   * Fully open this is the same place in the tile, so taking the shorter way shows no jump.
   */
  static homeward(phase: number, open: number) {
    const current = Number.isFinite(phase) ? phase - Math.floor(phase) : 0;
    return (current > 0.5 ? current - 1 : current) * this.clamp(open);
  }

  private static clamp(value: number) {
    return Number.isNaN(value) ? 0 : Math.max(0, Math.min(1, value));
  }

  private static ease(position: number, start: number, end: number) {
    const t = this.clamp((position - start) / (end - start));
    return t * t * (3 - 2 * t);
  }

  private readonly events = new AbortController();
  /** A short window (a phone on its side) has no room for the story; it keeps the opening. */
  private readonly media = matchMedia("(min-height: 560px) and (prefers-reduced-motion: no-preference)");
  private readonly motion = matchMedia("(prefers-reduced-motion: no-preference)");
  private readonly resizes: ResizeObserver;
  private readonly sightings: IntersectionObserver;
  private readonly stage: HTMLElement;
  private readonly scene: HTMLElement;
  private readonly hero: HTMLElement;
  private readonly controls: HTMLElement;
  private readonly playButton: HTMLButtonElement;
  private readonly playLabel: HTMLElement;
  private readonly layers: { element: HTMLElement; ratio: number; speed: number; grounded: boolean; phase: number }[];
  private animated: boolean | undefined;
  private open = 1;
  /** The world is whole and answers to the hand: before the camera moves, and once it is rebuilt. */
  private whole = true;
  private visible = false;
  private requested: boolean | undefined;
  private playing = false;
  private speed = 1;
  private previous: number | undefined;
  private frame = 0;
  private disposed = false;
  private drag: { id: number; x: number } | null = null;

  constructor(private readonly root: HTMLElement) {
    this.stage = this.element("[data-world-stage]");
    this.scene = this.element("[data-world-scene]");
    this.hero = this.element("[data-world-hero]");
    this.controls = this.element("[data-world-controls]");
    this.playButton = this.element<HTMLButtonElement>("[data-world-play]");
    this.playLabel = this.element("[data-world-play-label]");
    this.layers = Array.from(root.querySelectorAll<HTMLElement>("[data-world-layer]"), (element, index) => ({
      element,
      ratio: Number(element.dataset.worldTileRatio),
      speed: Number(element.dataset.worldParallax),
      grounded: index > 0,
      phase: 0,
    }));
    const { signal } = this.events;
    window.addEventListener("scroll", this.render, { passive: true, signal });
    window.addEventListener("resize", this.render, { signal });
    this.media.addEventListener("change", this.render, { signal });
    this.motion.addEventListener("change", this.motionChanged, { signal });
    document.addEventListener("visibilitychange", this.syncPlayback, { signal });
    this.playButton.addEventListener("click", () => {
      this.requested = !this.playing;
      this.syncPlayback();
    }, { signal });
    this.element<HTMLInputElement>("[data-world-speed]").addEventListener("input", event => {
      const value = (event.target as HTMLInputElement).valueAsNumber;
      this.speed = Number.isFinite(value) ? Math.max(0.25, Math.min(1.75, value)) : 1;
    }, { signal });
    this.scene.addEventListener("pointerdown", this.pointerDown, { signal });
    this.scene.addEventListener("pointermove", this.pointerMove, { signal });
    for (const name of ["pointerup", "pointercancel", "lostpointercapture"] as const) this.scene.addEventListener(name, this.pointerEnd, { signal });
    this.scene.addEventListener("keydown", this.keyDown, { signal });
    this.resizes = new ResizeObserver(this.render);
    this.resizes.observe(root);
    this.resizes.observe(this.stage);
    this.sightings = new IntersectionObserver(this.render, { threshold: [0, 0.25] });
    this.sightings.observe(this.stage);
    this.renderPlayback();
    this.render();
  }

  private element<T extends HTMLElement = HTMLElement>(selector: string): T {
    const element = this.root.querySelector<T>(selector);
    if (!element) throw new Error(`Missing landing world element: ${selector}`);
    return element;
  }

  private render = (): void => {
    if (this.disposed) return;
    if (this.animated !== this.media.matches) {
      this.animated = this.media.matches;
      // The pinned layout has to exist before its scroll distance is measured.
      if (this.animated) this.root.dataset.animated = "true";
      else delete this.root.dataset.animated;
    }
    const state = LandingWorldController.evaluate(this.animated
      ? LandingWorldController.progress(this.root.getBoundingClientRect().top, this.root.offsetHeight, this.stage.offsetHeight) : 0);
    for (const [field, property] of LandingWorldController.variables) this.root.style.setProperty(property, String(state[field]));
    this.root.dataset.phase = state.phase;
    this.open = state.phase === "opening" ? state.open : 1;
    // While only the picture shows, the layers behind it start again from where it has them.
    if (state.phase === "reference" && state.layersReveal === 0) for (const layer of this.layers) layer.phase = 0;
    this.whole = state.whole;
    this.scene.inert = !this.whole;
    this.controls.inert = !this.whole;
    this.hero.inert = state.heroOpacity < 0.5;
    const bounds = this.stage.getBoundingClientRect();
    this.visible = Math.min(bounds.bottom, window.innerHeight) > Math.max(bounds.top, 0);
    this.syncPlayback();
    this.renderTravel();
  };

  private syncPlayback = (): void => {
    if (this.disposed) return;
    const eligible = this.whole && this.visible && !document.hidden;
    if (!eligible) this.releaseDrag();
    const playing = eligible && !this.drag && (this.requested ?? this.motion.matches);
    if (playing === this.playing) return;
    this.playing = playing;
    this.previous = undefined;
    cancelAnimationFrame(this.frame);
    if (playing) this.frame = requestAnimationFrame(this.tick);
    this.renderPlayback();
  };

  private tick = (time: number): void => {
    if (!this.playing || this.disposed) return;
    const elapsed = this.previous === undefined ? 0 : Math.max(0, time - this.previous);
    this.previous = time;
    this.renderTravel(LandingWorldController.playbackPosition(elapsed * this.speed));
    this.frame = requestAnimationFrame(this.tick);
  };

  /** A changed preference stops the motion, and never restarts what the visitor paused. */
  private motionChanged = (): void => {
    this.requested = false;
    this.render();
  };

  private pointerDown = (event: PointerEvent): void => {
    if (!this.whole || this.drag || !event.isPrimary || event.button !== 0) return;
    this.drag = { id: event.pointerId, x: event.clientX };
    this.scene.setPointerCapture(event.pointerId);
    this.root.dataset.dragging = "true";
    this.scene.focus({ preventScroll: true });
    this.syncPlayback();
    event.preventDefault();
  };

  private pointerMove = (event: PointerEvent): void => {
    if (this.drag?.id !== event.pointerId) return;
    // The foreground follows the hand; distant layers move less.
    const distance = this.drag.x - event.clientX;
    this.drag.x = event.clientX;
    this.renderTravel(distance);
  };

  private pointerEnd = (event: PointerEvent): void => {
    if (this.drag?.id !== event.pointerId) return;
    this.releaseDrag();
    this.syncPlayback();
  };

  private releaseDrag(): void {
    if (!this.drag) return;
    const { id } = this.drag;
    this.drag = null;
    delete this.root.dataset.dragging;
    if (this.scene.hasPointerCapture(id)) this.scene.releasePointerCapture(id);
  }

  private keyDown = (event: KeyboardEvent): void => {
    if (!this.whole || this.drag || (event.key !== "ArrowLeft" && event.key !== "ArrowRight")) return;
    event.preventDefault();
    this.renderTravel(event.key === "ArrowRight" ? 48 : -48);
  };

  private renderTravel(distance = 0): void {
    // All planes share a height, read once before any write. A phase is a fraction of its tile, so
    // the camera can change the tile's size without replaying the distance already travelled.
    const height = this.layers[0]?.element.offsetHeight ?? 0;
    const opening = this.root.dataset.phase === "opening";
    for (const layer of this.layers) {
      const fit = opening && layer.grounded ? 1 - this.open * (1 - LandingWorldController.groundFit) : 1;
      const width = height * fit * layer.ratio;
      if (width <= 0) continue;
      layer.phase = LandingWorldController.panPhase(layer.phase, distance * layer.speed, width);
      layer.element.style.setProperty("--layer-fit", `${fit * 100}%`);
      layer.element.style.setProperty("--layer-travel", `${LandingWorldController.homeward(layer.phase, this.open) * width}px`);
    }
  }

  private renderPlayback(): void {
    const label = this.playing ? "Pause motion" : "Play motion";
    this.root.dataset.playback = this.playing ? "playing" : "paused";
    this.playButton.setAttribute("aria-label", label);
    this.playLabel.textContent = label;
  }

  dispose(): void {
    if (this.disposed) return;
    this.releaseDrag();
    this.disposed = true;
    this.events.abort();
    this.resizes.disconnect();
    this.sightings.disconnect();
    cancelAnimationFrame(this.frame);
    for (const name of ["animated", "phase", "playback"]) delete this.root.dataset[name];
    for (const [, property] of LandingWorldController.variables) this.root.style.removeProperty(property);
    for (const { element } of this.layers) for (const name of ["--layer-travel", "--layer-fit"]) element.style.removeProperty(name);
    for (const element of [this.scene, this.controls, this.hero]) element.inert = false;
  }
}
