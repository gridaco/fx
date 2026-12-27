import { describe, expect, test } from "bun:test";
import { LandingWorldController as World } from "./landing-world-controller";

/** Where in the page's scroll a moment of the picture's story is. */
const story = (position: number) => World.opening + position * (1 - World.opening);

describe("progress", () => {
  test("follows the pinned geometry without remembering earlier scroll", () => {
    expect(World.progress(300, 2340, 900)).toBe(0);
    expect(World.progress(-720, 2340, 900)).toBe(0.5);
    expect(World.progress(-4000, 2340, 900)).toBe(1);
    expect(World.progress(-720, 2400, 1200)).toBe(0.6);
  });

  test("rejects unusable geometry", () => {
    for (const [top, track, stage] of [[0, 0, 900], [0, 900, 900], [0, 600, 900], [0, 2340, 0], [NaN, 2340, 900], [0, Infinity, 900]]) {
      expect(World.progress(top, track, stage)).toBe(0);
    }
  });
});

describe("evaluate", () => {
  test("opens inside the world, with only the page's own words", () => {
    expect(World.evaluate(0)).toMatchObject({ phase: "opening", open: 1, heroOpacity: 1, introOpacity: 0, guideOpacity: 0, resultOpacity: 0 });
  });

  test("backs out until the world is the picture, before the picture is taken apart", () => {
    const picture = World.evaluate(World.opening);
    expect(picture).toMatchObject({ phase: "reference", open: 0, heroOpacity: 0, introOpacity: 1, referenceOpacity: 1, layersReveal: 0, breakout: 0 });
    expect(World.evaluate(World.opening - 0.001).referenceOpacity).toBe(1);
  });

  test("holds the separated layers, then assembles them before showing the controls", () => {
    expect(World.evaluate(story(0.3)).breakout).toBeCloseTo(1);
    expect(World.evaluate(story(0.41)).breakout).toBeCloseTo(1);
    expect(World.evaluate(story(0.51)).breakout).toBeCloseTo(0.5);
    expect(World.evaluate(story(0.61)).breakout).toBe(0);
    expect(World.evaluate(story(0.77)).resultOpacity).toBe(0);
    expect(World.evaluate(1)).toMatchObject({ phase: "playback", scene: 1, resultOpacity: 1, referenceOpacity: 0, guideOpacity: 0 });
  });

  test("moves only while the world is in one piece, and whenever the controls show", () => {
    expect([0, 0.2, World.opening, story(0.3), story(0.77)].map(position => World.evaluate(position).whole)).toEqual([true, false, false, false, false]);
    for (let step = 0; step <= 1000; step++) {
      const { whole, resultOpacity } = World.evaluate(step / 1000);
      if (resultOpacity > 0) expect(whole).toBe(true);
    }
  });

  test("runs the same way back", () => {
    const positions = [0.1, story(0.05), story(0.3), story(0.65), story(0.9)];
    const forward = positions.map(position => World.evaluate(position));
    expect(forward.map(state => state.phase)).toEqual(["opening", "reference", "layers", "assemble", "playback"]);
    expect([...positions].reverse().map(position => World.evaluate(position))).toEqual([...forward].reverse());
  });

  test("never jumps, and stays within bounds for any input", () => {
    for (let step = 0; step < 1000; step++) {
      const { phase: _before, whole: _wasWhole, ...before } = World.evaluate(step / 1000);
      const { phase: _after, whole: _isWhole, ...after } = World.evaluate((step + 1) / 1000);
      for (const key of Object.keys(before) as (keyof typeof before)[]) expect(Math.abs(after[key] - before[key])).toBeLessThan(0.03);
    }
    for (const input of [NaN, -Infinity, -20, 20, Infinity]) {
      const { phase: _phase, whole: _whole, ...values } = World.evaluate(input);
      for (const value of Object.values(values)) { expect(value).toBeGreaterThanOrEqual(0); expect(value).toBeLessThanOrEqual(1); }
    }
  });
});

describe("the pan", () => {
  test("moves at 27 pixels per second, and not at all for unusable times", () => {
    expect(World.playbackPosition(500)).toBe(13.5);
    expect(World.playbackPosition(86_400_000)).toBe(2_332_800);
    for (const elapsed of [NaN, Infinity, -Infinity, -1, 0]) expect(World.playbackPosition(elapsed)).toBe(0);
  });

  test("wraps in either direction and forgets completed loops", () => {
    expect(World.panPhase(0.1, -144, 720)).toBeCloseTo(0.9);
    expect(World.panPhase(0.9, 144, 720)).toBeCloseTo(0.1);
    expect(World.panPhase(0.1, -14400, 720)).toBeCloseTo(0.1);
  });

  test("small frames add up to one large one", () => {
    let phase = 0.25;
    for (let frame = 0; frame < 10000; frame++) phase = World.panPhase(phase, World.playbackPosition(16), 691.2);
    expect(phase).toBeCloseTo(World.panPhase(0.25, World.playbackPosition(160000), 691.2));
  });

  test("holds its place when a distance or tile is unusable", () => {
    for (const distance of [NaN, Infinity]) expect(World.panPhase(0.5, distance, 720)).toBe(0.5);
    for (const width of [NaN, Infinity, -1, 0]) expect(World.panPhase(0.5, 120, width)).toBe(0.5);
  });
});

describe("homeward", () => {
  test("fully open is the same place in the tile", () => {
    for (const phase of [0, 0.2, 0.5, 0.7, 0.99]) expect((World.homeward(phase, 1) + 1) % 1).toBeCloseTo(phase);
  });

  test("ends where the picture has every layer, by the shorter way", () => {
    for (const phase of [0.2, 0.7]) expect(World.homeward(phase, 0)).toBeCloseTo(0);
    expect(World.homeward(0.9, 0.5)).toBeCloseTo(-0.05);
    expect(World.homeward(0.1, 0.5)).toBeCloseTo(0.05);
  });
});
