/**
 * A tool label on one short line, for plain-text output (print mode, chat, export headings).
 * Labels keep the call's arguments uncut (up to LABEL_MAX in agent.ts) for the TUI's ctrl+o.
 */
export function shortLabel(text: string, max = 200) {
  const flat = text.replace(/\s+/g, " ")
  return flat.length > max ? `${flat.slice(0, max - 1)}…` : flat
}
