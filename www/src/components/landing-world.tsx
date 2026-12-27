"use client";

import { useEffect, useRef, type CSSProperties, type ReactNode } from "react";
import { Pause, Play } from "lucide-react";
import { site } from "../../site.config";
import { LandingWorldController } from "./landing-world-controller";
import styles from "./landing-world.module.css";

const art = `${site.base_path}/landing/wind-garden`;

/** Back to front, with how fast each one scrolls. Every layer repeats without a seam. */
const layers = [
  { id: "sky", name: "Sky", parallax: 0.08 },
  { id: "hills", name: "Hills", parallax: 0.22 },
  { id: "trees", name: "Trees", parallax: 0.45 },
  { id: "ground", name: "Ground", parallax: 0.75 },
  { id: "foreground", name: "Foreground", parallax: 1 },
] as const;

const steps = [["reference", "Artwork"], ["layers", "Seams"], ["assemble", "Depth"], ["playback", "Loop"]] as const;

/** The page opens inside this world, with `children` in its sky. No workflow runs in the page. */
export function LandingWorld({ children }: { children: ReactNode }) {
  const root = useRef<HTMLElement>(null);
  useEffect(() => {
    if (!root.current) return;
    const controller = new LandingWorldController(root.current);
    return () => controller.dispose();
  }, []);

  return <section ref={root} aria-label="Grida FX" data-testid="landing-world" className={styles.section}>
    <div className={styles.stage} data-world-stage>
      <div className={styles.visual}>
        <figure className={styles.reference} aria-hidden="true">
          <img src={`${art}/source.webp`} width={1280} height={720} draggable={false} alt="" />
          <figcaption>Source artwork</figcaption>
        </figure>
        <div className={styles.connection} aria-hidden="true"><i /><span>f(x)</span><i /></div>
        <div className={styles.world} data-world-scene role="group" tabIndex={0}
          aria-label="A landscape in five layers that scroll at different speeds. Drag it, or use the left and right arrow keys.">
          {layers.map((layer, index) => <div key={layer.id} className={styles.plane} aria-hidden="true"
            data-world-layer={layer.id} data-world-tile-ratio={1280 / 720} data-world-parallax={layer.parallax}
            style={{ "--layer-offset": index - 2, "--layer-image": `url(${art}/${layer.id}.webp)` } as CSSProperties}>
            <div className={styles.artwork} />
            <span className={styles.name}>{layer.name}</span>
          </div>)}
        </div>
      </div>

      <div className={styles.hero} data-world-hero>{children}</div>

      <div className={`fx-site-container ${styles.intro}`}>
        <h2>Build a world.<span>Layer by layer.</span></h2>
        <p>Build a looping game background with Grida FX.</p>
      </div>

      <div className={styles.steps} aria-hidden="true">
        {steps.map(([phase, label]) => <span key={phase} data-step={phase}>{label}</span>)}
      </div>

      <div className={styles.controls} data-world-controls>
        <button type="button" data-world-play aria-label="Play motion" className={styles.play}>
          <Play size={15} aria-hidden="true" className={styles.playIcon} />
          <Pause size={15} aria-hidden="true" className={styles.pauseIcon} />
          <span data-world-play-label className={styles.playLabel}>Play motion</span>
        </button>
        <label className={styles.speed}>
          <span>Speed</span>
          <input type="range" min="0.25" max="1.75" step="0.25" defaultValue="1" data-world-speed aria-label="Scene motion speed" />
        </label>
      </div>
    </div>
  </section>;
}
