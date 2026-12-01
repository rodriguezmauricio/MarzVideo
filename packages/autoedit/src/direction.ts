import { AI_DEPTHS, AI_GAPS, AI_MOTIONS, DEFAULT_AI_DIRECTION, type AiDepth, type AiDirection, type AiGap, type AiMotion, type Zoom } from "@marz/format";

/** One edit style: what the owner picks first. It sets the dials (energy, depth, transition, gap,
 * pace) and gives the AI the tone to edit in. The owner can change any dial afterwards, which
 * makes the style "custom". */
export type EditStyle = {
  id: string;
  label: string;
  /** One line shown under the name. */
  blurb: string;
  paceUs: number;
  energy: AiDirection["energy"];
  depth: AiDepth;
  motion: AiMotion;
  gap: AiGap;
  /** Given to the AI as the style of the whole edit. */
  tone: string;
};

export const EDIT_STYLES: readonly EditStyle[] = [
  {
    id: "clean",
    label: "Clean tutorial",
    blurb: "Serious and clear. Zooms only to show what you point at.",
    paceUs: 300_000,
    energy: 3,
    depth: "medium",
    motion: "smooth",
    gap: "normal",
    tone: "Serious, clear tutorial. Zoom only to show what the speaker points at or what has just appeared on screen. No decorative zooms and no punch-ins for effect. Cut dead air and ums but keep natural breathing room between sentences.",
  },
  {
    id: "punchy",
    label: "Punchy",
    blurb: "Fast and dynamic. Tight cuts, many quick zooms.",
    paceUs: 120_000,
    energy: 5,
    depth: "deep",
    motion: "snap",
    gap: "tight",
    tone: "Fast, energetic, dynamic. Short shots, hard cuts, no slow moments. Zoom often and deep on anything that changes on screen, on every click that matters, and punch in on strong claims. A viewer should never wait.",
  },
  {
    id: "calm",
    label: "Calm walkthrough",
    blurb: "Relaxed. Few zooms, pauses left so people can read.",
    paceUs: 450_000,
    energy: 1,
    depth: "subtle",
    motion: "slow",
    gap: "loose",
    tone: "Relaxed and unhurried. Very few zooms: only when something on screen is too small to read. Leave natural pauses so the viewer can take in the screen. Cut only long dead air and clear mistakes.",
  },
  {
    id: "funny",
    label: "Funny",
    blurb: "Comic timing. Punch-ins on jokes and reactions.",
    paceUs: 150_000,
    energy: 4,
    depth: "deep",
    motion: "snap",
    gap: "tight",
    tone: "Comedy timing. Cut dead air hard, but never the short beat right before a punchline: that pause is the joke. Punch in (emphasis) on punchlines, reactions, exaggerations, self-deprecating remarks and any moment the speaker is clearly being funny. Skip zooms on dull UI steps unless the step is the joke.",
  },
  {
    id: "demo",
    label: "Product demo",
    blurb: "Follows the action. Zooms on every click and change.",
    paceUs: 250_000,
    energy: 4,
    depth: "medium",
    motion: "smooth",
    gap: "normal",
    tone: "Product demo. Follow the action: when the speaker clicks, opens something, types or something visibly changes on screen, zoom to that area while it is being explained, then return to the full screen. Show every UI change that the speech depends on.",
  },
];

export const styleById = (id: string): EditStyle | undefined => EDIT_STYLES.find((s) => s.id === id);

/** The direction a style stands for (the brief stays as it is). */
export function directionForStyle(style: EditStyle, brief = ""): AiDirection {
  return { style: style.id, energy: style.energy, depth: style.depth, motion: style.motion, gap: style.gap, brief };
}

/** Seconds of recording per zoom (or punch-in) at each energy 1 to 5. */
const SECONDS_PER_ZOOM = [90, 60, 40, 25, 15] as const;

/** The most zooms and punch-ins the AI may place in a take of this length. Never zero for a take of
 * 5 seconds or more, so a short clip is not left flat. */
export function zoomBudget(energy: AiDirection["energy"], durationUs: number): number {
  const secs = durationUs / 1e6;
  if (secs < 5) return 0;
  return Math.max(1, Math.round(secs / SECONDS_PER_ZOOM[energy - 1]!));
}

/** Zoom rect width (a share of the source width) per depth. Medium keeps the M1 click zoom (0.5). */
export const DEPTH_WIDTH: Record<AiDepth, number> = { subtle: 0.7, medium: 0.5, deep: 0.35 };

/** Ease lengths and curve per transition. Smooth keeps the M2 zoom (0.4 s, in and out). */
export const MOTION_EASE: Record<AiMotion, { easing: Zoom["easing"]; inUs: number; outUs: number }> = {
  smooth: { easing: "easeInOutCubic", inUs: 400_000, outUs: 400_000 },
  snap: { easing: "easeOutCubic", inUs: 180_000, outUs: 280_000 },
  slow: { easing: "easeInOutCubic", inUs: 800_000, outUs: 800_000 },
};

/** A silence must be at least this long to be cut. Normal keeps the M2 value (0.8 s). */
export const GAP_US: Record<AiGap, number> = { tight: 450_000, normal: 800_000, loose: 1_300_000 };

/** The dials never leave their allowed values, whatever is on disk. */
export function cleanDirection(d: Partial<AiDirection> | undefined): AiDirection {
  const base = DEFAULT_AI_DIRECTION;
  const e = d?.energy;
  return {
    style: typeof d?.style === "string" && d.style ? d.style : base.style,
    energy: typeof e === "number" && e >= 1 && e <= 5 ? (Math.round(e) as AiDirection["energy"]) : base.energy,
    depth: AI_DEPTHS.includes(d?.depth as AiDepth) ? (d!.depth as AiDepth) : base.depth,
    motion: AI_MOTIONS.includes(d?.motion as AiMotion) ? (d!.motion as AiMotion) : base.motion,
    gap: AI_GAPS.includes(d?.gap as AiGap) ? (d!.gap as AiGap) : base.gap,
    brief: typeof d?.brief === "string" ? d.brief.slice(0, 1200) : "",
  };
}

/** The style the dials still match, else "custom": picking a style then moving a dial reads as custom. */
export function styleOf(d: AiDirection, paceUs: number): string {
  const s = styleById(d.style);
  if (!s) return "custom";
  return s.energy === d.energy && s.depth === d.depth && s.motion === d.motion && s.gap === d.gap && s.paceUs === paceUs ? s.id : "custom";
}
